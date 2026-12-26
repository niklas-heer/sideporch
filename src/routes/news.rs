//! What's new, for everyone who is signed in.

use axum::{Router, extract::State, routing::get};
use maud::Markup;

use super::shell_data;
use crate::{
    AppState,
    auth::CurrentUser,
    error::AppResult,
    news,
    views::{self, Shell},
};

pub fn router() -> Router<AppState> {
    Router::new().route("/whats-new", get(page))
}

async fn page(user: CurrentUser, State(state): State<AppState>) -> AppResult<Markup> {
    let user_id = user.id;
    state
        .db
        .call(move |conn| news::mark_seen(conn, user_id))
        .await?;
    let sidebar = shell_data(&state, user_id).await?;
    Ok(views::news::news_page(
        &Shell {
            user: &user,
            sidebar: &sidebar,
            current: None,
        },
        news::releases(),
    ))
}
