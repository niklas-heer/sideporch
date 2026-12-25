use std::fmt::Write as _;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    extract::{FromRequestParts, Request, State},
    http::{HeaderMap, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::{
    AppState,
    error::{AppError, AppResult},
    now_ms,
};

pub const SESSION_COOKIE: &str = "sideporch_session";
const SESSION_DAYS: i64 = 30;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A random, URL-safe token with 256 bits of entropy.
pub fn random_token() -> AppResult<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(AppError::internal)?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        }))
}

/// Compares secrets without stopping at the first difference.
pub fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Hashes a password with Argon2id on the blocking pool.
pub async fn hash_password(password: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(AppError::internal)
    })
    .await
    .map_err(AppError::internal)?
}

/// Whether a stored hash is a password at all. Accounts made with a passkey,
/// and some imported ones, have none.
pub fn has_password(hash: &str) -> bool {
    PasswordHash::new(hash).is_ok()
}

pub async fn verify_password(password: String, hash: String) -> AppResult<bool> {
    tokio::task::spawn_blocking(move || {
        // Accounts imported without a password have no valid hash.
        let Ok(parsed) = PasswordHash::new(&hash) else {
            return Ok(false);
        };
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(AppError::internal)?
}

/// The stored hash of the session a request was made with, if any.
pub fn request_session(headers: &HeaderMap) -> Option<Vec<u8>> {
    session_token(headers).map(|token| hash_token(&token))
}

/// For a write that adds a way into an account, inside its transaction:
/// whether the session the request was made with (`request_session`) still
/// exists and the account isn't being recovered. A request can wait a long
/// while after it was let in, such as for its body, and `sideporch
/// reset-link --reset-sign-in` may have ended that session meanwhile.
pub fn still_signed_in(
    conn: &rusqlite::Connection,
    session: Option<&[u8]>,
    user_id: i64,
) -> AppResult<bool> {
    let Some(session) = session else {
        return Ok(false);
    };
    Ok(session_open(conn, session, user_id)? && !crate::security::recovering(conn, user_id)?)
}

/// Whether a session still exists and its account is active.
pub fn session_open(conn: &rusqlite::Connection, session: &[u8], user_id: i64) -> AppResult<bool> {
    let mut statement = conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.user_id = ?2 AND s.expires_at > ?3 AND u.deactivated_at IS NULL)",
    )?;
    Ok(statement.query_row(params![session, user_id, now_ms()], |row| row.get(0))?)
}

/// Creates a session and returns the `Set-Cookie` value for it.
pub async fn start_session(state: &AppState, user_id: i64) -> AppResult<String> {
    let token = random_token()?;
    let token_hash = hash_token(&token);
    let now = now_ms();
    let expires = now.saturating_add(SESSION_DAYS.saturating_mul(DAY_MS));
    state
        .db
        .call(move |conn| {
            // Checked in the same transaction as the insert: `sideporch
            // reset-link --reset-sign-in` may run while someone signs in.
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (remote, recovering): (bool, bool) = tx.query_row(
                "SELECT instance_id IS NOT NULL, recovering_since IS NOT NULL FROM users WHERE id = ?1",
                [user_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            // People from other servers sign in there, never here.
            if remote {
                return Err(AppError::Forbidden);
            }
            if recovering {
                return Err(AppError::bad_request(crate::security::RECOVERING));
            }
            tx.execute(
                "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
                params![token_hash, user_id, now, expires],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(session_cookie(
        state,
        &token,
        SESSION_DAYS.saturating_mul(24 * 60 * 60),
    ))
}

pub fn clear_cookie(state: &AppState) -> String {
    session_cookie(state, "", 0)
}

fn session_cookie(state: &AppState, token: &str, max_age: i64) -> String {
    let secure = if state.secure_cookies { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

pub fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == SESSION_COOKIE && !value.is_empty()).then(|| value.to_owned())
        })
}

/// The signed-in user. Pages that need one redirect to the login form.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub display_name: String,
    pub is_admin: bool,
    /// Their theme, or the instance's default.
    pub choice: crate::themes::Choice,
    /// Their profile picture.
    pub avatar: Option<i64>,
    pub trust_level: u8,
    /// What their level and roles let them do.
    pub grants: crate::community::Grants,
    /// Until when a moderator timed them out, if they did.
    pub timed_out_until: Option<i64>,
    /// The sign-in policy asks them to add a passkey or an authenticator
    /// app first; every other page sends them there.
    pub must_secure: bool,
    /// What the server's speech models offer.
    pub speech: SpeechFlags,
}

/// Whether the server can read aloud, and take dictation.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpeechFlags {
    pub voice: bool,
    pub dictation: bool,
}

impl CurrentUser {
    pub const fn may(&self, permission: crate::community::Permission) -> bool {
        self.grants.has(permission)
    }

    /// Refuses unless they have `permission`.
    pub fn require(&self, permission: crate::community::Permission) -> AppResult<()> {
        if self.may(permission) {
            Ok(())
        } else {
            Err(AppError::bad_request(crate::community::refusal(permission)))
        }
    }
}

pub async fn lookup_session(state: &AppState, token: String) -> AppResult<Option<CurrentUser>> {
    let token_hash = hash_token(&token);
    let now = now_ms();
    let hash = token_hash.clone();
    let found = state
        .db
        .read(move |conn| load_session(conn, &hash, now))
        .await?;
    let Some((user, last_visit)) = found else {
        return Ok(None);
    };
    if last_visit == today(now) {
        return Ok(Some(user));
    }
    // The first request of the day counts as a visit, which can raise a
    // trust level.
    state
        .db
        .call(move |conn| {
            crate::community::record_visit(conn, user.id, now)?;
            Ok(load_session(conn, &token_hash, now)?.map(|(user, _)| user))
        })
        .await
}

fn today(now: i64) -> String {
    now.checked_div(crate::community::DAY_MS)
        .unwrap_or(0)
        .to_string()
}

/// The person a session belongs to, and the day of their last visit.
fn load_session(
    conn: &rusqlite::Connection,
    token_hash: &[u8],
    now: i64,
) -> AppResult<Option<(CurrentUser, String)>> {
    let found = conn
                .query_row(
                    "SELECT u.id, u.display_name, u.is_admin, u.theme, u.appearance, u.avatar_file_id,
                         COALESCE((SELECT value FROM settings WHERE key = 'appearance.theme'), ''),
                         COALESCE((SELECT value FROM settings WHERE key = 'appearance.mode'), ''),
                         u.last_visit_day, u.muted_until,
                         COALESCE((SELECT value FROM settings WHERE key = 'speech.voice_model'), '') != '',
                         COALESCE((SELECT value FROM settings WHERE key = 'speech.dictation_model'), '') != '',
                         u.trust_level
                     FROM sessions s JOIN users u ON u.id = s.user_id
                     WHERE s.token_hash = ?1 AND s.expires_at > ?2 AND u.deactivated_at IS NULL",
                    params![token_hash, now],
                    |row| {
                        Ok((
                            CurrentUser {
                                id: row.get(0)?,
                                display_name: row.get(1)?,
                                is_admin: row.get(2)?,
                                choice: crate::themes::Choice::resolve(
                                    &row.get::<_, String>(3)?,
                                    &row.get::<_, String>(4)?,
                                    &row.get::<_, String>(6)?,
                                    &row.get::<_, String>(7)?,
                                ),
                                avatar: row.get(5)?,
                                trust_level: row.get(12)?,
                                grants: crate::community::Grants::default(),
                                timed_out_until: row
                                    .get::<_, Option<i64>>(9)?
                                    .filter(|until| *until > now),
                                must_secure: false,
                                speech: SpeechFlags {
                                    voice: row.get(10)?,
                                    dictation: row.get(11)?,
                                },
                            },
                            row.get::<_, String>(8)?,
                        ))
                    },
                )
                .optional()?;
    let Some((mut user, last_visit)) = found else {
        return Ok(None);
    };
    user.grants = crate::community::grants(conn, user.id, user.is_admin, user.trust_level)?;
    let policy = crate::security::Policy::load(conn)?;
    if policy.require != crate::security::Requirement::None {
        user.must_secure =
            policy.needs_more(user.is_admin, crate::security::factors(conn, user.id)?);
    }
    Ok(Some((user, last_visit)))
}

/// Signs one session out. Its push subscription goes with it (see db.rs).
pub async fn end_session(state: &AppState, token: String) -> AppResult<()> {
    let token_hash = hash_token(&token);
    let user_id: Option<i64> = state
        .db
        .call(move |conn| {
            Ok(conn
                .query_row(
                    "DELETE FROM sessions WHERE token_hash = ?1 RETURNING user_id",
                    params![token_hash],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await?;
    if let Some(user_id) = user_id {
        state.hub.sessions_ended(user_id);
    }
    Ok(())
}

/// Rejection for [`CurrentUser`]: a redirect to the login page, which
/// sends people back to the page they wanted afterwards.
pub enum AuthRejection {
    Login(Option<String>),
    /// The sign-in policy wants more from them first.
    Secure,
    Error(AppError),
}

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        match self {
            Self::Login(Some(next)) => {
                Redirect::to(&format!("/login?next={}", encode_component(&next))).into_response()
            }
            Self::Login(None) => Redirect::to("/login").into_response(),
            Self::Secure => Redirect::to("/settings/security").into_response(),
            Self::Error(error) => error.into_response(),
        }
    }
}

/// Percent-encodes a query parameter value.
pub fn encode_component(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// A local path to go to after signing in, never another site.
pub fn safe_next(next: &str) -> Option<&str> {
    (next.starts_with('/') && !next.starts_with("//") && !next.contains('\\')).then_some(next)
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AuthRejection;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // Pages worth returning to after signing in, such as a shared link
        // or a tapped notification.
        let next = (parts.method == Method::GET)
            .then(|| parts.uri.path_and_query().map(ToString::to_string))
            .flatten()
            .filter(|path| path != "/");
        let token =
            session_token(&parts.headers).ok_or_else(|| AuthRejection::Login(next.clone()))?;
        let user = lookup_session(state, token)
            .await
            .map_err(AuthRejection::Error)?
            .ok_or(AuthRejection::Login(next))?;
        crate::access::seen(state, user.id, state.access.client_ip(parts));
        if user.is_admin
            && let Err(error) = crate::mail::learn_address(state, &parts.headers).await
        {
            tracing::warn!(?error, "could not keep this server's address");
        }
        // Until they meet the sign-in policy, people only reach the pages
        // that let them.
        let path = parts.uri.path();
        if user.must_secure
            && !["/settings/security", "/logout", "/webauthn/"]
                .iter()
                .any(|allowed| path.starts_with(allowed))
        {
            return Err(AuthRejection::Secure);
        }
        Ok(user)
    }
}

/// Rejects state-changing requests that a browser sent from another site.
/// Session cookies are `SameSite=Lax` too; this is the second layer.
/// Webhooks authenticate with their URL token and are exempt.
pub async fn same_origin(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if safe
        || request.uri().path().starts_with("/hooks/")
        || is_same_origin(request.headers(), state.public_url.as_deref())
    {
        next.run(request).await
    } else {
        AppError::Forbidden.into_response()
    }
}

/// Whether a request comes from this server's own pages, or not from a
/// browser at all.
pub fn is_same_origin(headers: &HeaderMap, public_url: Option<&str>) -> bool {
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|site| site == "cross-site")
    {
        return false;
    }
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return true;
    };
    if public_url.is_some_and(|url| url == origin) {
        return true;
    }
    let origin_host = origin.split_once("://").map(|(_, rest)| rest);
    ["x-forwarded-host", header::HOST.as_str()]
        .iter()
        .filter_map(|name| headers.get(*name).and_then(|value| value.to_str().ok()))
        .any(|host| origin_host == Some(host))
}
