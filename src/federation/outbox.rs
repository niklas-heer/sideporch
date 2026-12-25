//! Delivering events to other servers, in order, until they take them.

use std::time::Duration;

use super::{
    data::{self, Status},
    events::{Batch, Sent},
};
use crate::{AppState, error::AppResult, now_ms};

/// Events per request.
const BATCH: i64 = 50;
/// Bytes of events per request, unless one alone is larger. Servers before
/// 0.8.0 refuse requests over 256 KiB.
const BATCH_BYTES: usize = 200_000;
/// How often to look for events due again, besides being woken.
const TICK: Duration = Duration::from_secs(5);

/// Delivers queued events in the background.
pub fn start(state: AppState) {
    tokio::spawn(async move {
        loop {
            // A permit from notify_one() before this waits wakes it at once.
            drop(tokio::time::timeout(TICK, state.federation.wake.notified()).await);
            if let Err(error) = deliver_due(&state).await {
                tracing::warn!(%error, "delivering to other servers");
            }
        }
    });
}

/// Sends everything that's due, server by server.
pub async fn deliver_due(state: &AppState) -> AppResult<()> {
    let due = state.db.call(|conn| data::due(conn, now_ms())).await?;
    for instance_id in due {
        // Keep sending while this server takes what it gets.
        let mut limit = BATCH;
        loop {
            limit = match deliver_batch(state, instance_id, limit).await? {
                Outcome::Done => break,
                Outcome::More => BATCH,
                // One by one, to find the event it can't take.
                Outcome::TooLarge => 1,
            };
        }
    }
    Ok(())
}

enum Outcome {
    /// Nothing more to send now.
    Done,
    /// More events may wait.
    More,
    /// The other server refused the batch for its size.
    TooLarge,
}

/// The first of `waiting` that fit in a request, at least one.
fn that_fit(mut waiting: Vec<(i64, String)>) -> Vec<(i64, String)> {
    let mut bytes = 0_usize;
    let fit = waiting
        .iter()
        .take_while(|(_, json)| {
            bytes = bytes.saturating_add(json.len());
            bytes <= BATCH_BYTES
        })
        .count();
    waiting.truncate(fit.max(1));
    waiting
}

/// Sends up to `limit` events to `instance_id`.
async fn deliver_batch(state: &AppState, instance_id: i64, limit: i64) -> AppResult<Outcome> {
    let (instance, waiting) = state
        .db
        .call(move |conn| {
            Ok((
                data::instance(conn, instance_id)?,
                data::waiting(conn, instance_id, limit)?,
            ))
        })
        .await?;
    let Some(instance) = instance.filter(|instance| instance.status == Status::Connected) else {
        // Nothing goes to servers that aren't connected (any more).
        let ids: Vec<i64> = waiting.iter().map(|(id, _)| *id).collect();
        state
            .db
            .call(move |conn| data::delivered(conn, &ids))
            .await?;
        return Ok(Outcome::Done);
    };
    if waiting.is_empty() {
        return Ok(Outcome::Done);
    }
    let found = waiting.len();
    let waiting = that_fit(waiting);
    let ids: Vec<i64> = waiting.iter().map(|(id, _)| *id).collect();
    let events: Vec<Sent> = waiting
        .iter()
        .filter_map(|(_, json)| serde_json::from_str(json).ok())
        .collect();
    let more = ids.len() < found || i64::try_from(found).unwrap_or(0) >= limit;
    let body = serde_json::to_vec(&Batch { events }).map_err(crate::error::AppError::internal)?;
    let sent = state
        .federation
        .send("POST", &instance.url, "/federation/inbox", body)
        .await;
    match sent {
        Ok((status, _)) if (200..300).contains(&status) => {
            state
                .db
                .call(move |conn| data::delivered(conn, &ids))
                .await?;
            Ok(if more { Outcome::More } else { Outcome::Done })
        }
        // Waiting won't make it smaller, and would hold up everything after.
        Ok((413, _)) if ids.len() > 1 => Ok(Outcome::TooLarge),
        Ok((413, _)) => {
            tracing::warn!(server = %instance.handle, "another server refused an event for its size; leaving it out");
            state
                .db
                .call(move |conn| data::delivered(conn, &ids))
                .await?;
            Ok(Outcome::More)
        }
        outcome => {
            let error = match outcome {
                Ok((status, _)) => format!("{} answered {status}", instance.handle),
                Err(error) => error,
            };
            tracing::warn!(server = %instance.handle, %error, "could not deliver to another server; trying again later");
            let now = now_ms();
            state
                .db
                .call(move |conn| data::failed(conn, instance_id, &error, now))
                .await?;
            Ok(Outcome::Done)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_stay_small_enough_for_older_servers() {
        let event = |id: i64, size: usize| (id, "x".repeat(size));
        let ids = |waiting| {
            that_fit(waiting)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(vec![event(1, 10), event(2, 10)]), [1, 2]);
        assert_eq!(
            ids(vec![event(1, 150_000), event(2, 60_000), event(3, 10)]),
            [1]
        );
        // One that is too large on its own still goes, alone.
        assert_eq!(ids(vec![event(1, 900_000), event(2, 10)]), [1]);
    }
}
