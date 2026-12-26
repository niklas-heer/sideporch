use std::{collections::HashMap, fmt::Write as _};

use axum::{
    Form, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::Markup;
use serde::Deserialize;

use crate::{
    AppState, Setup,
    access::{self, ClientIp, Counted},
    assets,
    auth::{self, CurrentUser},
    automations,
    error::{AppError, AppResult},
    files::{self, MessageInput},
    messages::{self, Draft, Sender},
    now_ms, push,
    quotes::{self, Answering, Quoting},
    realtime, search,
    store::{self, ChannelKind},
    views::{self, AccountForm, ChannelView, Render, Shell},
    webhook,
};

mod account;
mod admin;
mod automation;
mod backups;
mod bans;
mod bots;
mod catch_up;
mod channels;
mod community;
mod credentials;
pub mod federation;
mod gifs;
mod later;
mod message;
mod news;
mod notifications;
mod oidc;
mod profile;
mod security;
mod settings;
mod speech;
mod statistics;
mod updates;

pub use gifs::Posted as GifPosted;
pub use message::message_href;

pub use automation::{Change, apply_change, restore_version, run_lint, run_test, sharing};
pub use bans::DURATIONS as BAN_DURATIONS;

/// Messages shown per page of channel history.
const PAGE_SIZE: usize = 100;
const PAGE_FETCH: u32 = 101;
pub const MAX_MESSAGE_CHARS: usize = 10_000;
const INVITE_DAYS: i64 = 7;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/home", get(home))
        .route("/login", get(login_form).post(login))
        .route("/logout", post(logout))
        .route("/setup", get(open_setup_form).post(open_setup))
        .route("/setup/{token}", get(setup_form).post(setup))
        .route("/join/{token}", get(join_form).post(join))
        .route("/channels/new", get(new_channel_form))
        .route("/channels", post(create_channel))
        .route("/c/{channel_id}", get(channel))
        .route("/c/{channel_id}/t/{message_id}", get(thread))
        .route(
            "/c/{channel_id}/messages",
            post(post_message).layer(DefaultBodyLimit::max(files::UPLOAD_BODY_LIMIT)),
        )
        .route("/c/{channel_id}/polls", post(create_poll))
        .route("/c/{channel_id}/m/{message_id}/react", get(react_page))
        .route("/c/{channel_id}/m/{message_id}/reactions", post(react))
        .route("/files/{file_id}", get(files::download))
        .route(
            "/emoji",
            get(files::emoji_page)
                .post(files::add_emoji)
                .layer(DefaultBodyLimit::max(files::UPLOAD_BODY_LIMIT)),
        )
        .route("/emoji/{name}/delete", post(files::delete_emoji))
        .route("/search", get(search::search))
        .route("/search/suggest", get(search::suggest))
        .route("/commands", get(commands))
        .route("/push/key", get(push::public_key))
        .route("/push/subscriptions", post(push::subscribe))
        .route("/push/unsubscribe", post(push::unsubscribe))
        .route("/c/{channel_id}/settings", get(channel_settings))
        .route("/c/{channel_id}/topic", post(set_topic))
        .route("/c/{channel_id}/webhooks", post(create_webhook))
        .route(
            "/c/{channel_id}/webhooks/{webhook_id}/delete",
            post(delete_webhook),
        )
        .route("/dm/{user_id}", get(direct_message))
        .route("/dm", post(group_direct_message))
        .route("/people", get(people))
        .route("/invites", post(create_invite))
        .route("/invites/{token}/revoke", post(revoke_invite))
        .route("/hooks/{token}", post(incoming_webhook))
        .route("/ws", get(realtime::connect))
        .route("/healthz", get(|| async { "ok" }))
        .merge(automation::router())
        .merge(settings::router())
        .merge(notifications::router())
        .merge(profile::router())
        .merge(admin::router())
        .merge(account::router())
        .merge(gifs::router())
        .merge(message::router())
        .merge(catch_up::router())
        .merge(channels::router())
        .merge(later::router())
        .merge(backups::router())
        .merge(community::router())
        .merge(security::router())
        .merge(oidc::router())
        .merge(credentials::router())
        .merge(bots::router())
        .merge(crate::api::router())
        .merge(news::router())
        .merge(updates::router())
        .merge(federation::router())
        .merge(speech::router())
        .merge(statistics::router())
        .merge(bans::router())
        .merge(assets::router())
        .merge(crate::cloudflare::router())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::same_origin,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::cloudflare::require,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::access::refuse_banned,
        ))
        .layer(middleware::from_fn(security_headers))
        .layer(middleware::from_fn(crate::compress::gzip))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(state)
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    // Files bring a stricter policy of their own.
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' https: http: data: blob:; style-src 'self' 'unsafe-inline'; \
             script-src 'self'; connect-src 'self' https://api.klipy.com; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    );
    // Pages hold what only their reader may see. Without this, the Back
    // button shows them again after signing out.
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// The URL people use to reach this server, for invite and webhook links.
pub fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    if let Some(url) = &state.public_url {
        return url.clone();
    }
    let header_value = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let scheme = header_value("x-forwarded-proto").unwrap_or("http");
    let host = header_value("x-forwarded-host")
        .or_else(|| header_value(header::HOST.as_str()))
        .unwrap_or("localhost");
    format!("{scheme}://{host}")
}

fn redirect_with_cookie(to: &str, cookie: &str) -> AppResult<Response> {
    let mut response = Redirect::to(to).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(cookie).map_err(AppError::internal)?,
    );
    Ok(response)
}

async fn signed_in(state: &AppState, headers: &HeaderMap) -> AppResult<Option<CurrentUser>> {
    match auth::session_token(headers) {
        Some(token) => auth::lookup_session(state, token).await,
        None => Ok(None),
    }
}

async fn index(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    if signed_in(&state, &headers).await?.is_none() {
        match state.setup() {
            Setup::Open | Setup::Secret { .. } => {
                return Ok(Redirect::to("/setup").into_response());
            }
            Setup::Done => {}
        }
        return Ok(Redirect::to("/login").into_response());
    }
    let home = state.db.call(|conn| store::home_channel(conn)).await?;
    Ok(home
        .map_or_else(
            || Redirect::to("/home"),
            |id| Redirect::to(&format!("/c/{id}")),
        )
        .into_response())
}

pub async fn shell_data(state: &AppState, user_id: i64) -> AppResult<store::Sidebar> {
    let updates = std::sync::Arc::clone(&state.updates);
    state
        .db
        .read(move |conn| sidebar_with_update(conn, &updates, user_id))
        .await
}

/// The sidebar, with the reminder to update Sideporch for admins.
pub fn sidebar_with_update(
    conn: &rusqlite::Connection,
    updates: &crate::updates::Updates,
    user_id: i64,
) -> AppResult<store::Sidebar> {
    let mut sidebar = store::sidebar(conn, user_id)?;
    sidebar.level_up = crate::community::level_up(conn, user_id)?;
    let demo = crate::demo::Demo::load(conn)?;
    sidebar.demo = demo.enabled.then(|| demo.notice());
    let (is_admin, seen, created_at): (bool, String, i64) = conn.query_row(
        "SELECT is_admin, news_seen, created_at FROM users WHERE id = ?1",
        [user_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    sidebar.news = crate::news::unseen(&seen, created_at);
    sidebar.paused = crate::notifications::paused_label(conn, user_id, crate::now_ms())?;
    sidebar.sounds = crate::sounds::settings(conn, user_id)?.enabled;
    if is_admin {
        sidebar.update = updates.notice(conn, user_id, crate::now_ms())?;
        sidebar.backup_failed = crate::checkup::backup_failed(conn)?;
    }
    Ok(sidebar)
}

async fn home(user: CurrentUser, State(state): State<AppState>) -> AppResult<Markup> {
    let sidebar = shell_data(&state, user.id).await?;
    Ok(views::home_page(&Shell {
        user: &user,
        sidebar: &sidebar,
        current: None,
    }))
}

// Accounts

#[derive(Deserialize)]
struct LoginForm {
    username: String,
    password: String,
    next: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct NextQuery {
    pub next: Option<String>,
}

async fn login_form(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<NextQuery>,
) -> AppResult<Response> {
    let next = query.next.as_deref().and_then(auth::safe_next);
    if signed_in(&state, &headers).await?.is_some() {
        return Ok(Redirect::to(next.unwrap_or("/")).into_response());
    }
    let (notice, next) = match crate::cloudflare::at_login(&state, &headers).await? {
        crate::cloudflare::AtLogin::Nothing => (None, next),
        crate::cloudflare::AtLogin::SignIn(user_id) => {
            return security::after_first_step(&state, user_id, next).await;
        }
        crate::cloudflare::AtLogin::Explain { notice, next: then } => (Some(notice), next.or(then)),
    };
    let registration = registration(&state).await?;
    Ok(views::login_page(notice.as_deref(), "", next, &registration).into_response())
}

async fn login(
    State(state): State<AppState>,
    ClientIp(address): ClientIp,
    Form(form): Form<LoginForm>,
) -> AppResult<Response> {
    let username = form.username.trim().to_owned();
    let next = form
        .next
        .as_deref()
        .and_then(auth::safe_next)
        .map(ToOwned::to_owned);
    let per_address = state.access.sign_in_limit(address);
    let from_address = address.map(Counted::FailedSignIn);
    let as_account = Counted::FailedSignInAs(username.to_lowercase());
    let paused = sign_in_paused(&state, from_address.as_ref(), per_address, &as_account);
    if let Some(wait) = paused {
        let error = format!(
            "Too many wrong passwords. Try again in {}.",
            access::wait_text(wait)
        );
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            views::login_page(
                Some(&error),
                &username,
                next.as_deref(),
                &registration(&state).await?,
            ),
        )
            .into_response());
    }
    let lookup = username.clone();
    let record = state
        .db
        .call(move |conn| store::login_record(conn, &lookup))
        .await?;
    let verified = match record {
        Some((id, hash)) => auth::verify_password(form.password, hash)
            .await?
            .then_some(id),
        None => None,
    };
    if let Some(user_id) = verified {
        // With passkeys required, a password only works until someone has one.
        let passkey_only = state
            .db
            .call(move |conn| {
                Ok(crate::security::Policy::load(conn)?.require
                    == crate::security::Requirement::Passkeys
                    && crate::security::factors(conn, user_id)?.passkeys > 0)
            })
            .await?;
        if passkey_only {
            return Ok((
                StatusCode::UNAUTHORIZED,
                views::login_page(
                    Some("This Sideporch signs in with passkeys. Use the passkey button below."),
                    &username,
                    next.as_deref(),
                    &registration(&state).await?,
                ),
            )
                .into_response());
        }
    }
    let Some(user_id) = verified else {
        if let Some(counted) = from_address {
            state.access.count(counted);
        }
        state.access.count(as_account);
        let waiting_name = username.clone();
        let waiting = state
            .db
            .call(move |conn| crate::community::is_waiting(conn, &waiting_name))
            .await?;
        let error = if waiting {
            "Your request to join is still waiting. You can sign in once someone lets you in."
        } else {
            "That username and password don't match."
        };
        return Ok((
            StatusCode::UNAUTHORIZED,
            views::login_page(
                Some(error),
                &username,
                next.as_deref(),
                &registration(&state).await?,
            ),
        )
            .into_response());
    };
    state.access.forget(&as_account);
    security::after_first_step(&state, user_id, next.as_deref()).await
}

/// How long signing in waits after too many wrong passwords from one
/// address, or for one account.
fn sign_in_paused(
    state: &AppState,
    from_address: Option<&Counted>,
    per_address: access::Limit,
    as_account: &Counted,
) -> Option<std::time::Duration> {
    from_address
        .and_then(|counted| state.access.check(counted, per_address).err())
        .or_else(|| {
            state
                .access
                .check(as_account, access::SIGN_IN_PER_ACCOUNT)
                .err()
        })
}

/// What the login page offers.
async fn registration(state: &AppState) -> AppResult<views::LoginOptions> {
    let public_url = state.public_url.clone();
    state
        .db
        .call(move |conn| {
            let mail = crate::mail::sends_links(conn, public_url.as_deref())?;
            let demo = crate::demo::Demo::load(conn)?;
            Ok(views::LoginOptions {
                demo: demo.enabled.then_some(demo),
                registration: crate::community::Joining::load(conn)?.registration,
                email_links: mail && crate::security::Policy::load(conn)?.email_links,
                email_resets: mail,
                oidc: {
                    let setup = crate::oidc::Setup::load(conn)?;
                    setup.configured().then(|| setup.button_label().to_owned())
                },
            })
        })
        .await
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    if let Some(token) = auth::session_token(&headers) {
        auth::end_session(&state, token).await?;
    }
    // Cloudflare Access would sign them right back in otherwise. Reached
    // directly, not through Access, there's no Access to sign out of.
    let to = if state.cloudflare.is_some() && headers.contains_key(crate::cloudflare::HEADER) {
        crate::cloudflare::LOGOUT
    } else {
        "/login"
    };
    redirect_with_cookie(to, &auth::clear_cookie(&state))
}

#[derive(Deserialize)]
struct AccountInput {
    display_name: String,
    username: String,
    #[serde(default)]
    password: String,
    /// A passkey made for this form, as app.js sends it, instead of a
    /// password.
    #[serde(default)]
    passkey: String,
}

/// The setup form: the account, and the setup code when one is needed.
#[derive(Deserialize)]
struct SetupInput {
    #[serde(flatten)]
    account: AccountInput,
    #[serde(default)]
    setup_code: String,
}

struct ValidAccount {
    display_name: String,
    username: String,
    secret: credentials::Secret,
}

/// Checks a new account's name and username, returning them tidied.
fn check_names(display_name: &str, username: &str) -> Result<(String, String), &'static str> {
    let display_name = display_name.trim().to_owned();
    let username = username.trim().to_lowercase();
    let username_ok = (2..=32).contains(&username.chars().count())
        && username
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'));
    if !(1..=64).contains(&display_name.chars().count()) {
        return Err("Enter a name between 1 and 64 characters.");
    }
    if !username_ok {
        return Err(
            "Usernames are 2 to 32 characters: letters, numbers, dots, dashes and underscores.",
        );
    }
    Ok((display_name, username))
}

fn validate_account(input: AccountInput) -> Result<ValidAccount, (&'static str, AccountForm)> {
    let form = AccountForm {
        display_name: input.display_name.trim().to_owned(),
        username: input.username.trim().to_lowercase(),
    };
    let (display_name, username) = match check_names(&input.display_name, &input.username) {
        Ok(names) => names,
        Err(error) => return Err((error, form)),
    };
    let secret = if input.passkey.is_empty() {
        if !(8..=256).contains(&input.password.chars().count()) {
            return Err(("Choose a password with at least 8 characters.", form));
        }
        credentials::Secret::Password(input.password)
    } else {
        credentials::Secret::Passkey(input.passkey)
    };
    Ok(ValidAccount {
        display_name,
        username,
        secret,
    })
}

/// How `/setup` looks for the current setup mode. Without a code or link,
/// Cloudflare Access is what claims the server, when it's set up.
const fn setup_mode(setup: &Setup, access: Option<&String>) -> Option<views::SetupMode> {
    match setup {
        Setup::Done => None,
        Setup::Open if access.is_some() => Some(views::SetupMode::CloudflareAccess),
        Setup::Open => Some(views::SetupMode::Open),
        Setup::Secret { chosen, .. } => Some(views::SetupMode::Code { chosen: *chosen }),
    }
}

async fn open_setup_form(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    if state.setup() == Setup::Done {
        return Ok(Redirect::to("/login").into_response());
    }
    let access = match crate::cloudflare::setup_gate(&state, &headers).await {
        Ok(access) => access,
        Err(refused) => return Ok(*refused),
    };
    let Some(mode) = setup_mode(&state.setup(), access.as_ref()) else {
        return Ok(Redirect::to("/login").into_response());
    };
    Ok(views::setup_page("/setup", mode, None, &AccountForm::default(), "").into_response())
}

async fn open_setup(
    State(state): State<AppState>,
    ClientIp(address): ClientIp,
    headers: HeaderMap,
    Form(input): Form<SetupInput>,
) -> AppResult<Response> {
    let setup = state.setup();
    if setup == Setup::Done {
        return Err(AppError::NotFound);
    }
    let access = match crate::cloudflare::setup_gate(&state, &headers).await {
        Ok(access) => access,
        Err(refused) => return Ok(*refused),
    };
    let Some(mode) = setup_mode(&setup, access.as_ref()) else {
        return Err(AppError::NotFound);
    };
    if let Setup::Secret { .. } = setup {
        let refuse = |status, error: &str, input: SetupInput| {
            let form = AccountForm {
                display_name: input.account.display_name.trim().to_owned(),
                username: input.account.username.trim().to_lowercase(),
            };
            (
                status,
                views::setup_page("/setup", mode, Some(error), &form, ""),
            )
                .into_response()
        };
        // Count wrong codes per address before anything costly happens.
        let counted = address.map(Counted::SetupCode);
        if let Some(wait) = counted
            .as_ref()
            .and_then(|counted| state.access.check(counted, access::SETUP_CODE).err())
        {
            let error = format!(
                "Too many wrong setup codes. Try again in {}.",
                access::wait_text(wait)
            );
            return Ok(refuse(StatusCode::TOO_MANY_REQUESTS, &error, input));
        }
        if !state.setup_code_matches(&input.setup_code) {
            if let Some(counted) = counted {
                state.access.count(counted);
            }
            return Ok(refuse(
                StatusCode::FORBIDDEN,
                "That isn't the setup code.",
                input,
            ));
        }
    }
    let code = input.setup_code;
    create_first_account(
        &state,
        &headers,
        "/setup",
        mode,
        input.account,
        &code,
        access,
    )
    .await
}

async fn setup_form(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> AppResult<Response> {
    if !state.setup_link_matches(&token) {
        return Err(AppError::NotFound);
    }
    if let Err(refused) = crate::cloudflare::setup_gate(&state, &headers).await {
        return Ok(*refused);
    }
    Ok(views::setup_page(
        &format!("/setup/{token}"),
        views::SetupMode::Link,
        None,
        &AccountForm::default(),
        "",
    )
    .into_response())
}

async fn setup(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Form(input): Form<AccountInput>,
) -> AppResult<Response> {
    if !state.setup_link_matches(&token) {
        return Err(AppError::NotFound);
    }
    let access = match crate::cloudflare::setup_gate(&state, &headers).await {
        Ok(access) => access,
        Err(refused) => return Ok(*refused),
    };
    create_first_account(
        &state,
        &headers,
        &format!("/setup/{token}"),
        views::SetupMode::Link,
        input,
        "",
        access,
    )
    .await
}

/// Creates the first account, an admin, unless someone was faster.
///
/// `code` is the setup code that was already checked, kept in the form so
/// a mistake in the account doesn't mean typing it again. `access_email`,
/// the address Cloudflare Access vouched for, becomes the admin's.
async fn create_first_account(
    state: &AppState,
    headers: &HeaderMap,
    action: &str,
    mode: views::SetupMode,
    input: AccountInput,
    code: &str,
    access_email: Option<String>,
) -> AppResult<Response> {
    let refuse = |error: &str, form: &AccountForm| {
        Ok((
            StatusCode::BAD_REQUEST,
            views::setup_page(action, mode, Some(error), form, code),
        )
            .into_response())
    };
    let account = match validate_account(input) {
        Ok(account) => account,
        Err((error, form)) => return refuse(error, &form),
    };
    let form = AccountForm {
        display_name: account.display_name.clone(),
        username: account.username.clone(),
    };
    let credential = match credentials::prepare(
        state,
        headers,
        action,
        &account.username,
        &account.display_name,
        account.secret,
    )
    .await
    {
        Ok(credential) => credential,
        Err(AppError::BadRequest(error)) => return refuse(&error, &form),
        Err(error) => return Err(error),
    };
    let now = now_ms();
    let created = state
        .db
        .call(move |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if store::user_count(&tx)? > 0 {
                return Ok(None);
            }
            let id = store::create_user(
                &tx,
                &account.username,
                &account.display_name,
                credential.password_hash(),
                true,
                now,
            )?;
            credential.attach(&tx, id, now)?;
            if let Some(email) = &access_email {
                crate::security::set_email(&tx, id, Some(email))?;
            }
            store::create_channel(&tx, "general", false, id, now)?;
            tx.commit()?;
            Ok(Some(id))
        })
        .await?;
    let user_id = created.ok_or(AppError::NotFound)?;
    state.finish_setup();
    let cookie = auth::start_session(state, user_id).await?;
    redirect_with_cookie("/", &cookie)
}

/// Tells automations someone joined, and signs the new account in.
async fn welcome(
    state: &AppState,
    user_id: i64,
    display_name: String,
    username: String,
) -> AppResult<Response> {
    state
        .automations
        .event(automations::Event::MemberJoined(automations::MemberEvent {
            user: display_name,
            username,
        }));
    let cookie = auth::start_session(state, user_id).await?;
    redirect_with_cookie("/", &cookie)
}

async fn check_invite(state: &AppState, token: &str) -> AppResult<()> {
    let token = token.to_owned();
    let now = now_ms();
    let valid = state
        .db
        .call(move |conn| store::invite_is_valid(conn, &token, now))
        .await?;
    if valid {
        Ok(())
    } else {
        Err(AppError::Gone(
            "This invite link has expired or was revoked. Ask for a new one.".to_owned(),
        ))
    }
}

async fn join_form(State(state): State<AppState>, Path(token): Path<String>) -> AppResult<Markup> {
    check_invite(&state, &token).await?;
    Ok(views::join_page(&token, None, &AccountForm::default()))
}

async fn join(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Form(input): Form<AccountInput>,
) -> AppResult<Response> {
    check_invite(&state, &token).await?;
    let account = match validate_account(input) {
        Ok(account) => account,
        Err((error, form)) => {
            return Ok((
                StatusCode::BAD_REQUEST,
                views::join_page(&token, Some(error), &form),
            )
                .into_response());
        }
    };
    let credential = match credentials::prepare(
        &state,
        &headers,
        &format!("/join/{token}"),
        &account.username,
        &account.display_name,
        account.secret,
    )
    .await
    {
        Ok(credential) => credential,
        Err(AppError::BadRequest(error)) => {
            let form = AccountForm {
                display_name: account.display_name,
                username: account.username,
            };
            return Ok((
                StatusCode::BAD_REQUEST,
                views::join_page(&token, Some(&error), &form),
            )
                .into_response());
        }
        Err(error) => return Err(error),
    };
    let now = now_ms();
    let invite = token.clone();
    let username = account.username.clone();
    let display_name = account.display_name.clone();
    let created = state
        .db
        .call(move |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if !store::invite_is_valid(&tx, &invite, now)? {
                return Ok(Err(
                    "This invite link has expired or was revoked. Ask for a new one.",
                ));
            }
            if store::username_taken(&tx, &username)? {
                return Ok(Err("That username is taken. Try another one."));
            }
            let id = store::create_user(
                &tx,
                &username,
                &display_name,
                credential.password_hash(),
                false,
                now,
            )?;
            credential.attach(&tx, id, now)?;
            store::record_invite_use(&tx, &invite)?;
            tx.commit()?;
            Ok(Ok(id))
        })
        .await?;
    match created {
        Ok(user_id) => welcome(&state, user_id, account.display_name, account.username).await,
        Err(error) => {
            let form = AccountForm {
                display_name: account.display_name,
                username: account.username,
            };
            Ok((
                StatusCode::BAD_REQUEST,
                views::join_page(&token, Some(error), &form),
            )
                .into_response())
        }
    }
}

// Channels

#[derive(Deserialize)]
struct HistoryQuery {
    /// Shows the messages before this one.
    before: Option<i64>,
    /// Shows this message with those around it.
    around: Option<i64>,
    /// The message to answer in the message box, without JavaScript.
    reply: Option<i64>,
}

/// How many messages after the one it's about a page around it shows.
const AFTER_SIZE: u32 = 25;

/// The messages of one page of a channel, oldest first.
struct History {
    messages: Vec<store::Message>,
    /// The id to page back from, if there are older messages.
    older: Option<i64>,
    /// Whether the channel has messages after these.
    newer: bool,
}

fn history(
    conn: &rusqlite::Connection,
    channel_id: i64,
    query: &HistoryQuery,
) -> AppResult<History> {
    let before = query.around.map(|id| id.saturating_add(1)).or(query.before);
    let mut messages = store::channel_messages(conn, channel_id, before, PAGE_FETCH)?;
    let older = if messages.len() > PAGE_SIZE {
        messages.remove(0);
        messages.first().map(|message| message.id)
    } else {
        None
    };
    if let Some(id) = query.around {
        messages.extend(store::messages_after(
            conn, channel_id, None, id, AFTER_SIZE,
        )?);
    }
    let newer = match (before, messages.last()) {
        (Some(_), Some(last)) => store::has_messages_after(conn, channel_id, last.id)?,
        (Some(_), None) => true,
        (None, _) => false,
    };
    Ok(History {
        messages,
        older,
        newer,
    })
}

async fn channel(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    Query(query): Query<HistoryQuery>,
) -> AppResult<Markup> {
    render_channel(&state, &user, channel_id, query, None).await
}

async fn thread(
    user: CurrentUser,
    State(state): State<AppState>,
    Path((channel_id, message_id)): Path<(i64, i64)>,
    Query(query): Query<HistoryQuery>,
) -> AppResult<Markup> {
    render_channel(&state, &user, channel_id, query, Some(message_id)).await
}

/// Marks a channel read up to its newest message, if the page shows that,
/// and the open thread, for someone who may see them.
fn mark_opened(
    conn: &rusqlite::Connection,
    user_id: i64,
    channel_id: i64,
    query: &HistoryQuery,
    thread: Option<i64>,
) -> AppResult<()> {
    store::channel_for(conn, channel_id, user_id)?.ok_or(AppError::NotFound)?;
    if let Some(root_id) = thread {
        store::message(conn, root_id)?
            .filter(|root| root.channel_id == channel_id && root.parent_id.is_none())
            .ok_or(AppError::NotFound)?;
        store::mark_thread_read(conn, user_id, root_id)?;
        // A phone shows the thread and not the channel. Where both fit,
        // app.js reports the channel as read.
        return store::mark_read_but_for_thread(conn, user_id, channel_id, root_id);
    }
    let past = query.before.is_some() || query.around.is_some();
    if past && history(conn, channel_id, query)?.newer {
        return Ok(());
    }
    if let Some(latest) = store::latest_message_id(conn, channel_id)? {
        store::mark_read(conn, user_id, channel_id, latest)?;
    }
    Ok(())
}

async fn render_channel(
    state: &AppState,
    user: &CurrentUser,
    channel_id: i64,
    query: HistoryQuery,
    thread: Option<i64>,
) -> AppResult<Markup> {
    let user_id = user.id;
    let vault = std::sync::Arc::clone(&state.vault);
    let updates = std::sync::Arc::clone(&state.updates);
    // Opening a page marks what it shows as read. That is the only write, so
    // the rest runs where it doesn't hold up anyone's messages.
    let query = state
        .db
        .call(move |conn| {
            mark_opened(conn, user_id, channel_id, &query, thread)?;
            Ok(query)
        })
        .await?;
    let (channel, history, reply, thread, sidebar, ctx) = state
        .db
        .read(move |conn| {
            let channel =
                store::channel_for(conn, channel_id, user_id)?.ok_or(AppError::NotFound)?;
            let history = history(conn, channel_id, &query)?;
            let reply = match query.reply {
                Some(id) if quotes::quotable(conn, channel_id, thread, id)? => {
                    quotes::original(conn, id)?
                }
                _ => None,
            };
            let thread = match thread {
                Some(root_id) => {
                    let root = store::message(conn, root_id)?
                        .filter(|root| root.channel_id == channel_id && root.parent_id.is_none())
                        .ok_or(AppError::NotFound)?;
                    let replies = store::replies(conn, root_id)?;
                    Some((root, replies))
                }
                None => None,
            };
            let sidebar = sidebar_with_update(conn, &updates, user_id)?;
            let ctx = store::render_context(conn)?;
            let favorites = store::picker_emoji(conn, user_id)?;
            let gifs = crate::gifs::settings(conn, &vault)?;
            let shown: Vec<&store::Message> = history
                .messages
                .iter()
                .chain(
                    thread
                        .iter()
                        .flat_map(|(root, replies)| std::iter::once(root).chain(replies)),
                )
                .collect();
            let saved = store::saved_ids(conn, user_id, &shown)?;
            let pins = store::pinned_count(conn, channel_id)?;
            let edit_window = messages::edit_window(conn)?;
            let following = match &thread {
                Some((root, _)) => store::following_thread(conn, user_id, root.id)?,
                None => false,
            };
            let days = views::Days::new(
                crate::later::zone(&store::user_timezone(conn, user_id)?),
                jiff::Timestamp::now(),
            );
            Ok((
                channel,
                history,
                reply,
                thread,
                sidebar,
                (
                    ctx,
                    favorites,
                    gifs,
                    saved,
                    (pins, edit_window, following, days),
                ),
            ))
        })
        .await?;
    let (ctx, favorites, gifs, saved, (pins, edit_window, following, days)) = ctx;
    let shell = Shell {
        user,
        sidebar: &sidebar,
        current: Some(channel.id),
    };
    Ok(views::channel_page(
        &shell,
        &ChannelView {
            channel: &channel,
            messages: &history.messages,
            older: history.older,
            newer: history.newer,
            reply: reply.as_ref(),
            thread: thread
                .as_ref()
                .map(|(root, replies)| (root, replies.as_slice())),
            following,
            render: &Render::for_user(&ctx, user_id).with_saved(&saved),
            favorites: &favorites,
            gifs: &gifs,
            pins,
            edit_window,
            days: &days,
        },
    ))
}

/// Browsers running app.js send this header and read `204` as success.
pub fn wants_no_content(headers: &HeaderMap) -> bool {
    headers.contains_key("x-sideporch-fetch")
}

/// The text of a sent message, which needs text, a file or a GIF.
fn message_text(input: &MessageInput) -> AppResult<String> {
    let body = input.body.trim().to_owned();
    if body.is_empty() && input.files.is_empty() && input.gif.is_none() {
        return Err(AppError::bad_request(
            "Write something or attach a file before sending.",
        ));
    }
    if body.chars().count() > MAX_MESSAGE_CHARS {
        return Err(AppError::bad_request(
            "Messages can be at most 10,000 characters long.",
        ));
    }
    Ok(body)
}

async fn post_message(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    headers: HeaderMap,
    input: MessageInput,
) -> AppResult<Response> {
    let body = message_text(&input)?;
    let user_id = user.id;
    let channel = state
        .db
        .call(move |conn| store::channel_for(conn, channel_id, user_id))
        .await?
        .ok_or(AppError::NotFound)?;
    // A retry of a send that was stored: answer as the first did. Checked
    // before uploads, GIF lookups and command or spam checks run again.
    if let Some(nonce) = &input.client_nonce
        && let Some(earlier) =
            messages::earlier_send(&state, user_id, channel_id, nonce.clone()).await?
    {
        return Ok(sent_response(&headers, &earlier));
    }
    // Checked again when the message is stored; this comes before uploads.
    let parent_id = input.parent_id;
    let quote = picked_quote(&state, channel_id, parent_id, input.quote_id).await?;
    let refusal = (!channel.may_write(input.parent_id.is_some()))
        .then(|| AppError::bad_request(channel.write_refusal(input.parent_id.is_some())));
    if let Some(send_at) = &input.send_at {
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        check_post(&state, &user, &body, false).await?;
        if !input.files.is_empty() || input.gif.is_some() {
            return Err(AppError::bad_request(
                "Only text can be scheduled. Send files and GIFs right away.",
            ));
        }
        let notice =
            later::schedule(&state, user_id, channel_id, parent_id, quote, body, send_at).await?;
        return Ok(command_answer(
            &headers,
            channel_id,
            input.parent_id,
            &[notice],
        ));
    }
    if let Some(text) = builtin_poll(&state, &body, &input) {
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        user.require(crate::community::Permission::CreatePolls)?;
        check_post(&state, &user, &text, false).await?;
        let target = (channel_id, input.parent_id, input.quote_id);
        return post_poll(&state, &user, target, &text, &headers).await;
    }
    if input.files.is_empty()
        && let Some((name, text)) = automations::CommandCall::parse(&body)
        && let Some(answers) =
            run_command(&state, &user, &channel, input.parent_id, name, text).await?
    {
        return Ok(command_answer(
            &headers,
            channel_id,
            input.parent_id,
            &answers,
        ));
    }
    // Slash commands still work; what would be posted is checked here.
    if let Some(refusal) = refusal {
        return Err(refusal);
    }
    check_post(&state, &user, &body, !input.files.is_empty()).await?;
    let gif = match input.gif {
        Some(posted) => Some(gifs::resolve(&state, posted).await?),
        None => None,
    };
    if channel.left {
        // Writing in a public channel you left brings it back.
        state
            .db
            .call(move |conn| store::set_channel_hidden(conn, user_id, channel_id, false))
            .await?;
    }
    let files = files::store_uploads(&state, user_id, input.files).await?;
    let message = messages::post(
        &state,
        Draft {
            channel_id,
            parent_id: input.parent_id,
            sender: Sender::User(user_id),
            body,
            attachments: Vec::new(),
            files,
            gif,
            poll: None,
            buttons: Vec::new(),
            client_nonce: input.client_nonce,
            quote: input.quote_id.map(Answering::Picked),
        },
    )
    .await?;
    Ok(sent_response(&headers, &message))
}

/// What a message about to be sent quotes, if it may.
async fn picked_quote(
    state: &AppState,
    channel_id: i64,
    parent_id: Option<i64>,
    quote_id: Option<i64>,
) -> AppResult<Option<Quoting>> {
    let Some(id) = quote_id else {
        return Ok(None);
    };
    state
        .db
        .call(move |conn| {
            let thread = parent_id
                .map(|parent| store::thread_root(conn, channel_id, parent))
                .transpose()?;
            quotes::settle(conn, channel_id, thread, Answering::Picked(id)).map(Some)
        })
        .await
}

/// What a sent message answers with: `204` for app.js, otherwise a redirect
/// to the thread or channel it went to. A retried send gets the same answer.
fn sent_response(headers: &HeaderMap, message: &store::Message) -> Response {
    if wants_no_content(headers) {
        return StatusCode::NO_CONTENT.into_response();
    }
    let channel_id = message.channel_id;
    let target = message.parent_id.map_or_else(
        || format!("/c/{channel_id}"),
        |parent| format!("/c/{channel_id}/t/{parent}"),
    );
    Redirect::to(&target).into_response()
}

/// Checks that `user` may post this now: see [`crate::community::check_message`].
pub async fn check_post(
    state: &AppState,
    user: &CurrentUser,
    body: &str,
    files: bool,
) -> AppResult<()> {
    let user = user.clone();
    let body = body.to_owned();
    let now = now_ms();
    state
        .db
        .call(move |conn| crate::community::check_message(conn, &user, &body, files, now))
        .await
}

/// The text after `/poll`, unless an automation took the command.
fn builtin_poll(state: &AppState, body: &str, input: &MessageInput) -> Option<String> {
    let (name, text) = automations::CommandCall::parse(body)?;
    let taken = state
        .automations
        .commands()
        .iter()
        .any(|command| command.name == "poll");
    (input.files.is_empty() && name == "poll" && !taken).then_some(text)
}

/// Posts a poll from `/poll`, or explains how to write one. The target is
/// its channel, its thread and the message it answers.
async fn post_poll(
    state: &AppState,
    user: &CurrentUser,
    (channel_id, parent_id, quote_id): (i64, Option<i64>, Option<i64>),
    text: &str,
    headers: &HeaderMap,
) -> AppResult<Response> {
    let Some((question, spec)) = crate::polls::parse_command(text) else {
        return Ok(command_answer(
            headers,
            channel_id,
            parent_id,
            &["Write a poll like `/poll Where do we eat? | Pizza | Tacos`, with 2 to 10 options. Start with `ranked` to have people rank the options, or `multiple` to let them pick several: `/poll ranked Where do we eat? | Pizza | Tacos | Soup`.".to_owned()],
        ));
    };
    messages::post(
        state,
        Draft {
            channel_id,
            parent_id,
            sender: Sender::User(user.id),
            body: question,
            attachments: Vec::new(),
            files: Vec::new(),
            gif: None,
            poll: Some(spec),
            buttons: Vec::new(),
            client_nonce: None,
            quote: quote_id.map(Answering::Picked),
        },
    )
    .await?;
    if wants_no_content(headers) {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(Redirect::to(&format!("/c/{channel_id}")).into_response())
}

#[derive(Deserialize)]
struct PollForm {
    question: String,
    #[serde(default, deserialize_with = "files::optional_id")]
    quote_id: Option<i64>,
    /// One option per line.
    options: String,
    #[serde(default)]
    kind: String,
    parent_id: Option<i64>,
}

/// Posts a poll from the composer's poll form.
async fn create_poll(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<PollForm>,
) -> AppResult<Response> {
    let user_id = user.id;
    let channel = state
        .db
        .call(move |conn| store::channel_for(conn, channel_id, user_id))
        .await?
        .ok_or(AppError::NotFound)?;
    let reply = form.parent_id.is_some();
    if !channel.may_write(reply) {
        return Err(AppError::bad_request(channel.write_refusal(reply)));
    }
    user.require(crate::community::Permission::CreatePolls)?;
    let kind = crate::polls::Kind::parse(&form.kind).unwrap_or_default();
    let question = form.question.trim().to_owned();
    check_post(
        &state,
        &user,
        &format!("{question}\n{}", form.options),
        false,
    )
    .await?;
    let spec = crate::polls::Spec::new(
        kind,
        &question,
        form.options.lines().map(ToOwned::to_owned).collect(),
    )
    .map_err(AppError::bad_request)?;
    let message = messages::post(
        &state,
        Draft {
            channel_id,
            parent_id: form.parent_id,
            sender: Sender::User(user_id),
            body: question,
            attachments: Vec::new(),
            files: Vec::new(),
            gif: None,
            poll: Some(spec),
            buttons: Vec::new(),
            client_nonce: None,
            quote: form.quote_id.map(Answering::Picked),
        },
    )
    .await?;
    if wants_no_content(&headers) {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(Redirect::to(&message_href(&message)).into_response())
}

/// Runs a slash command and returns its private answers, or `None` if no
/// automation registered the command, so the text is posted as a message.
async fn run_command(
    state: &AppState,
    user: &CurrentUser,
    channel: &store::Channel,
    thread_id: Option<i64>,
    name: String,
    text: String,
) -> AppResult<Option<Vec<String>>> {
    let commands = state.automations.commands();
    let registered = |wanted: &str| commands.iter().any(|command| command.name == wanted);
    if name == "remind" && !registered("remind") {
        return Ok(Some(vec![
            crate::later::remind_command(state, user.id, &text).await?,
        ]));
    }
    if name == "help" && !registered("help") {
        let mut help = String::from("**Commands**\n");
        for (name, usage, description) in BUILT_IN_COMMANDS {
            if !registered(name) {
                let usage = if usage.is_empty() {
                    String::new()
                } else {
                    format!(" {usage}")
                };
                // Writing to a String cannot fail.
                let _ = writeln!(help, "- `/{name}{usage}`: {description}");
            }
        }
        if commands.is_empty() {
            help.push_str("\nAdmins add more in automations with `sideporch.command`.");
        }
        for command in &commands {
            let usage = if command.usage.is_empty() {
                String::new()
            } else {
                format!(" {}", command.usage)
            };
            let description = if command.description.is_empty() {
                String::new()
            } else {
                format!(": {}", command.description)
            };
            // Writing to a String cannot fail.
            let _ = writeln!(
                help,
                "- `/{}{usage}`{description} ({})",
                command.name, command.automation
            );
        }
        return Ok(Some(vec![help]));
    }
    let user_id = user.id;
    let username = state
        .db
        .call(move |conn| {
            Ok(conn.query_row(
                "SELECT username FROM users WHERE id = ?1",
                [user_id],
                |row| row.get::<_, String>(0),
            )?)
        })
        .await?;
    let call = automations::CommandCall {
        name: name.clone(),
        text,
        user: user.display_name.clone(),
        username,
        channel: if channel.kind == ChannelKind::Public {
            channel.name.clone()
        } else {
            String::new()
        },
        channel_id: channel.id,
        thread_id,
    };
    let Some(reply) = state.automations.command(call).await else {
        return Ok(None);
    };
    let mut answers = reply.responses;
    if let Some(error) = reply.error {
        answers.push(format!("The `/{name}` command failed: {error}"));
    }
    Ok(Some(answers))
}

/// Shows command answers to the person who ran the command only.
fn command_answer(
    headers: &HeaderMap,
    channel_id: i64,
    parent_id: Option<i64>,
    answers: &[String],
) -> Response {
    if wants_no_content(headers) {
        let notices: Vec<String> = answers
            .iter()
            .map(|answer| views::ephemeral_notice(answer).into_string())
            .collect();
        return axum::Json(serde_json::json!({ "ephemeral": notices })).into_response();
    }
    let target = parent_id.map_or_else(
        || format!("/c/{channel_id}"),
        |parent| format!("/c/{channel_id}/t/{parent}"),
    );
    Redirect::to(&target).into_response()
}

/// Commands Sideporch answers itself unless an automation takes the name.
const BUILT_IN_COMMANDS: &[(&str, &str, &str)] = &[
    ("help", "", "List the commands"),
    ("remind", "me <when> to <what>", "Remind yourself later"),
    (
        "poll",
        "[ranked|multiple] Question? | Option | Option",
        "Ask everyone to vote, pick several, or rank the options",
    ),
];

/// Slash commands for the composer's suggestions.
async fn commands(_: CurrentUser, State(state): State<AppState>) -> axum::Json<serde_json::Value> {
    let mut list: Vec<serde_json::Value> = state
        .automations
        .commands()
        .into_iter()
        .map(|command| {
            serde_json::json!({
                "name": command.name,
                "usage": command.usage,
                "description": command.description,
            })
        })
        .collect();
    for (name, usage, description) in BUILT_IN_COMMANDS {
        if !list.iter().any(|command| command["name"] == *name) {
            list.push(
                serde_json::json!({ "name": name, "usage": usage, "description": description }),
            );
        }
    }
    axum::Json(serde_json::Value::Array(list))
}

async fn react_page(
    user: CurrentUser,
    State(state): State<AppState>,
    Path((channel_id, message_id)): Path<(i64, i64)>,
) -> AppResult<Markup> {
    let user_id = user.id;
    let updates = std::sync::Arc::clone(&state.updates);
    let (sidebar, ctx) = state
        .db
        .call(move |conn| {
            store::channel_for(conn, channel_id, user_id)?.ok_or(AppError::NotFound)?;
            store::message(conn, message_id)?
                .filter(|message| message.channel_id == channel_id)
                .ok_or(AppError::NotFound)?;
            Ok((
                sidebar_with_update(conn, &updates, user_id)?,
                (
                    store::render_context(conn)?,
                    store::picker_emoji(conn, user_id)?,
                ),
            ))
        })
        .await?;
    let (ctx, favorites) = ctx;
    let shell = Shell {
        user: &user,
        sidebar: &sidebar,
        current: Some(channel_id),
    };
    Ok(views::react_page(
        &shell, channel_id, message_id, &ctx, &favorites,
    ))
}

#[derive(Deserialize)]
struct ReactionForm {
    emoji: String,
}

async fn react(
    user: CurrentUser,
    State(state): State<AppState>,
    Path((channel_id, message_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<ReactionForm>,
) -> AppResult<Response> {
    crate::community::check_not_timed_out(&user)?;
    let emoji = form.emoji.trim().trim_matches(':').to_owned();
    messages::toggle_reaction(&state, user.id, channel_id, message_id, emoji).await?;
    if wants_no_content(&headers) {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(Redirect::to(&format!("/c/{channel_id}#m{message_id}")).into_response())
}

async fn new_channel_form(user: CurrentUser, State(state): State<AppState>) -> AppResult<Markup> {
    let sidebar = shell_data(&state, user.id).await?;
    let shell = Shell {
        user: &user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::new_channel_page(&shell, None, "", false))
}

#[derive(Deserialize)]
struct ChannelForm {
    name: String,
    /// A checkbox: present when the channel is private.
    private: Option<String>,
}

pub fn normalize_channel_name(raw: &str) -> Option<String> {
    let name = raw
        .trim()
        .trim_start_matches('#')
        .trim()
        .to_lowercase()
        .replace(' ', "-");
    let valid = (1..=40).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    valid.then_some(name)
}

async fn create_channel(
    user: CurrentUser,
    State(state): State<AppState>,
    Form(form): Form<ChannelForm>,
) -> AppResult<Response> {
    let user_id = user.id;
    let now = now_ms();
    let private = form.private.is_some();
    user.require(if private {
        crate::community::Permission::CreatePrivateChannels
    } else {
        crate::community::Permission::CreateChannels
    })?;
    let result = match normalize_channel_name(&form.name) {
        Some(name) => {
            state
                .db
                .call(move |conn| {
                    if store::channel_name_taken(conn, &name)? {
                        return Ok(Err("A channel with that name already exists."));
                    }
                    let id = store::create_channel(conn, &name, private, user_id, now)?;
                    let username: String = conn.query_row(
                        "SELECT username FROM users WHERE id = ?1",
                        [user_id],
                        |row| row.get(0),
                    )?;
                    Ok(Ok((id, name, username)))
                })
                .await?
        }
        None => Err("Use 1 to 40 lowercase letters, numbers, dashes or underscores."),
    };
    match result {
        Ok((id, name, username)) => {
            // Automations only hear about channels everyone can see.
            if !private {
                state.automations.event(automations::Event::ChannelCreated(
                    automations::ChannelEvent {
                        channel: name,
                        channel_id: id,
                        user: user.display_name.clone(),
                        username,
                    },
                ));
            }
            Ok(Redirect::to(&format!("/c/{id}")).into_response())
        }
        Err(error) => {
            let sidebar = shell_data(&state, user.id).await?;
            let shell = Shell {
                user: &user,
                sidebar: &sidebar,
                current: None,
            };
            Ok((
                StatusCode::BAD_REQUEST,
                views::new_channel_page(&shell, Some(error), &form.name, private),
            )
                .into_response())
        }
    }
}

/// Loads a public or private channel the user may manage.
pub async fn managed_channel(
    state: &AppState,
    user: &CurrentUser,
    channel_id: i64,
) -> AppResult<store::Channel> {
    let user_id = user.id;
    let channel = state
        .db
        .call(move |conn| store::channel_for(conn, channel_id, user_id))
        .await?
        .ok_or(AppError::NotFound)?;
    if channel.kind == ChannelKind::Direct {
        Err(AppError::NotFound)
    } else {
        Ok(channel)
    }
}

async fn channel_settings(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Markup> {
    let channel = managed_channel(&state, &user, channel_id).await?;
    let user_id = user.id;
    let private = channel.kind == ChannelKind::Private;
    let updates = std::sync::Arc::clone(&state.updates);
    let (hooks, sidebar, people, servers) = state
        .db
        .call(move |conn| {
            let people = (
                if private {
                    store::members(conn, channel_id)?
                } else {
                    Vec::new()
                },
                store::users(conn)?,
                store::channel_managers(conn, channel_id)?,
            );
            let servers = (
                crate::federation::data::shared_with(conn, channel_id)?,
                crate::federation::data::instances(conn)?
                    .into_iter()
                    .filter(|instance| {
                        instance.status == crate::federation::data::Status::Connected
                    })
                    .collect::<Vec<_>>(),
            );
            Ok((
                (
                    store::webhooks(conn, channel_id)?,
                    store::outgoing_webhooks(conn, channel_id)?,
                ),
                sidebar_with_update(conn, &updates, user_id)?,
                people,
                servers,
            ))
        })
        .await?;
    let (hooks, outgoing) = hooks;
    let (shares, connected) = servers;
    let shell = Shell {
        user: &user,
        sidebar: &sidebar,
        current: Some(channel.id),
    };
    Ok(views::channel_settings_page(
        &shell,
        &views::ChannelSettings {
            channel: &channel,
            hooks: &hooks,
            base_url: &base_url(&state, &headers),
            members: &people.0,
            everyone: &people.1,
            managers: &people.2,
            outgoing: &outgoing,
            shares: &shares,
            connected: &connected,
            federating: state.federation.handle().is_some(),
        },
    ))
}

#[derive(Deserialize)]
struct TopicForm {
    topic: String,
}

async fn set_topic(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    Form(form): Form<TopicForm>,
) -> AppResult<Response> {
    managed_channel(&state, &user, channel_id).await?;
    let topic: String = form.topic.trim().chars().take(200).collect();
    state
        .db
        .call(move |conn| store::set_topic(conn, channel_id, &topic))
        .await?;
    Ok(Redirect::to(&format!("/c/{channel_id}/settings")).into_response())
}

#[derive(Deserialize)]
struct WebhookForm {
    name: String,
}

async fn create_webhook(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(channel_id): Path<i64>,
    Form(form): Form<WebhookForm>,
) -> AppResult<Response> {
    managed_channel(&state, &user, channel_id).await?;
    let name: String = form.name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err(AppError::bad_request(
            "Give the webhook a name, such as the tool that will use it.",
        ));
    }
    let token = auth::random_token()?;
    let user_id = user.id;
    let now = now_ms();
    state
        .db
        .call(move |conn| store::create_webhook(conn, channel_id, &name, &token, user_id, now))
        .await?;
    Ok(Redirect::to(&format!("/c/{channel_id}/settings")).into_response())
}

async fn delete_webhook(
    user: CurrentUser,
    State(state): State<AppState>,
    Path((channel_id, webhook_id)): Path<(i64, i64)>,
) -> AppResult<Response> {
    managed_channel(&state, &user, channel_id).await?;
    state
        .db
        .call(move |conn| store::delete_webhook(conn, channel_id, webhook_id))
        .await?;
    Ok(Redirect::to(&format!("/c/{channel_id}/settings")).into_response())
}

async fn incoming_webhook(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let parsed = match webhook::parse(content_type, &body) {
        Ok(parsed) => parsed,
        Err(rejection) => return (StatusCode::BAD_REQUEST, rejection.code()).into_response(),
    };
    let override_channel = parsed.channel.clone();
    let target = state
        .db
        .call(move |conn| {
            let Some(hook) = store::webhook_by_token(conn, &token)? else {
                return Ok(None);
            };
            // Like Mattermost, a payload may pick another public channel by name.
            let channel_id = match override_channel.as_deref() {
                Some(name) => store::public_channel_id(conn, name)?.unwrap_or(hook.channel_id),
                None => hook.channel_id,
            };
            Ok(Some((hook, channel_id)))
        })
        .await;
    let (hook, channel_id) = match target {
        Ok(Some(target)) => target,
        Ok(None) => return (StatusCode::NOT_FOUND, "no_service").into_response(),
        Err(error) => {
            tracing::error!(?error, "webhook lookup failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal_error").into_response();
        }
    };
    let draft = Draft {
        channel_id,
        parent_id: None,
        sender: Sender::Webhook {
            id: hook.id,
            name: parsed.username.unwrap_or(hook.name),
            icon: parsed.icon_url,
        },
        body: parsed.text,
        attachments: parsed.attachments,
        files: Vec::new(),
        gif: None,
        poll: None,
        buttons: Vec::new(),
        client_nonce: None,
        quote: None,
    };
    match messages::post(&state, draft).await {
        Ok(_) => (StatusCode::OK, "ok").into_response(),
        Err(error) => {
            tracing::error!(?error, "webhook delivery failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal_error").into_response()
        }
    }
}

// People and invites

async fn direct_message(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(other): Path<i64>,
) -> AppResult<Response> {
    let user_id = user.id;
    let now = now_ms();
    let may_start = user.may(crate::community::Permission::StartDirectMessages);
    let channel_id = state
        .db
        .call(move |conn| {
            if !store::user_exists(conn, other)? {
                return Err(AppError::NotFound);
            }
            // Anyone may answer a conversation that already exists, and
            // write notes to themselves.
            if !may_start
                && other != user_id
                && !store::direct_channel_exists(conn, &[user_id, other])?
            {
                return Err(AppError::bad_request(crate::community::refusal(
                    crate::community::Permission::StartDirectMessages,
                )));
            }
            store::direct_channel(conn, user_id, other, now)
        })
        .await?;
    Ok(Redirect::to(&format!("/c/{channel_id}")).into_response())
}

/// Opens a conversation with several people, ticked on the People page.
async fn group_direct_message(
    user: CurrentUser,
    State(state): State<AppState>,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    let user_id = user.id;
    let now = now_ms();
    let may_start = user.may(crate::community::Permission::StartDirectMessages);
    let others: Vec<i64> = form
        .keys()
        .filter_map(|key| key.strip_prefix("person_")?.parse().ok())
        .collect();
    let channel_id = state
        .db
        .call(move |conn| {
            let mut members = others.clone();
            members.push(user_id);
            // Anyone may answer a conversation that already exists, as with
            // two people.
            if !may_start && !store::direct_channel_exists(conn, &members)? {
                return Err(AppError::bad_request(crate::community::refusal(
                    crate::community::Permission::StartDirectMessages,
                )));
            }
            store::group_direct_channel(conn, user_id, &others, now)
        })
        .await?;
    Ok(Redirect::to(&format!("/c/{channel_id}")).into_response())
}

async fn people(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Markup> {
    let user_id = user.id;
    let is_admin = user.may(crate::community::Permission::InvitePeople);
    let now = now_ms();
    let updates = std::sync::Arc::clone(&state.updates);
    let (users, invites, sidebar, servers) = state
        .db
        .call(move |conn| {
            let invites = if is_admin {
                store::active_invites(conn, now)?
            } else {
                Vec::new()
            };
            let servers: Vec<String> = crate::federation::data::instances(conn)?
                .into_iter()
                .filter(|instance| instance.status == crate::federation::data::Status::Connected)
                .map(|instance| {
                    if instance.name.is_empty() {
                        instance.handle
                    } else {
                        instance.name
                    }
                })
                .collect();
            Ok((
                store::users(conn)?,
                invites,
                sidebar_with_update(conn, &updates, user_id)?,
                servers,
            ))
        })
        .await?;
    let shell = Shell {
        user: &user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::people_page(
        &shell,
        &users,
        &invites,
        &base_url(&state, &headers),
        &servers,
    ))
}

async fn create_invite(user: CurrentUser, State(state): State<AppState>) -> AppResult<Response> {
    if !user.may(crate::community::Permission::InvitePeople) {
        return Err(AppError::Forbidden);
    }
    let token = auth::random_token()?;
    let now = now_ms();
    let expires = now.saturating_add(INVITE_DAYS.saturating_mul(24 * 60 * 60 * 1000));
    let user_id = user.id;
    state
        .db
        .call(move |conn| store::create_invite(conn, &token, user_id, now, expires))
        .await?;
    Ok(Redirect::to("/people").into_response())
}

async fn revoke_invite(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Response> {
    if !user.may(crate::community::Permission::InvitePeople) {
        return Err(AppError::Forbidden);
    }
    state
        .db
        .call(move |conn| store::revoke_invite(conn, &token))
        .await?;
    Ok(Redirect::to("/people").into_response())
}

#[cfg(test)]
mod tests {
    use super::normalize_channel_name;

    #[test]
    fn normalizes_channel_names() {
        assert_eq!(
            normalize_channel_name(" #Garden Club ").as_deref(),
            Some("garden-club")
        );
        assert_eq!(
            normalize_channel_name("alerts_2").as_deref(),
            Some("alerts_2")
        );
        assert_eq!(normalize_channel_name("bad/name"), None);
        assert_eq!(normalize_channel_name("#"), None);
    }
}
