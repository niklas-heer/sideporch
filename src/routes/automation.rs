//! Automation pages, the editor's JSON endpoints, and automation webhooks.

use axum::{
    Form, Json, Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{any, get, post},
};
use std::collections::HashMap;

use maud::Markup;
use serde::{Deserialize, Serialize};

use super::{base_url, shell_data};
use crate::{
    AppState, ai,
    auth::CurrentUser,
    automations::{self, Language, Libraries, TestTrigger, WebhookRequest, settings, tooling},
    error::{AppError, AppResult},
    now_ms,
    store::{self, AutomationEdit},
    views::{self, Shell},
};

pub mod catalogue;
pub mod sharing;

/// Runs shown in the editor.
const SHOWN_RUNS: i64 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/automations", get(list).post(create))
        .route("/automations/new", get(new))
        .route("/automations/lint", post(lint))
        .route("/automations/format", post(format))
        .route("/automations/test", post(test))
        .route("/automations/ai", post(write_with_ai))
        .route("/automations/{automation_id}", get(edit).post(update))
        .route("/automations/{automation_id}/delete", post(delete))
        .route("/automations/{automation_id}/settings", post(save_settings))
        .route(
            "/automations/{automation_id}/webhook-token",
            post(new_hook_token),
        )
        .route(
            "/automations/{automation_id}/versions/{version_id}/restore",
            post(restore),
        )
        .route("/hooks/automations/{token}", any(hook))
        .route("/hooks/automations/{token}/{*path}", any(hook_path))
        .merge(sharing::router())
        .merge(catalogue::router())
}

const fn require_admin(user: &CurrentUser) -> AppResult<()> {
    if user.is_admin {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

#[derive(Deserialize)]
struct ListQuery {
    /// How many automations an import just added.
    imported: Option<usize>,
}

async fn list(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> AppResult<Markup> {
    require_admin(&user)?;
    let (list, origins, settings) = state
        .db
        .call(|conn| {
            Ok((
                store::automations(conn)?,
                store::automation_origins(conn)?,
                automations::Settings::load(conn)?,
            ))
        })
        .await?;
    // Only automations from the store or a web address can have an update,
    // so the store is read only when one of them is installed.
    let updates = if origins.is_empty() {
        HashMap::new()
    } else {
        automations::catalogue::index(&state, &settings)
            .await
            .map_or_else(
                |_| HashMap::new(),
                |entries| automations::catalogue::newer_versions(&origins, &entries),
            )
    };
    let sidebar = shell_data(&state, user.id).await?;
    let shell = Shell {
        user: &user,
        sidebar: &sidebar,
        current: None,
    };
    let triggers = state.automations.triggers();
    Ok(views::automations::list_page(
        &shell,
        &list,
        &triggers,
        query.imported,
        &updates,
    ))
}

async fn render_editor(
    state: &AppState,
    user: &CurrentUser,
    editor: &views::automations::Editor<'_>,
) -> AppResult<Markup> {
    let sidebar = shell_data(state, user.id).await?;
    let shell = Shell {
        user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::automations::editor_page(&shell, editor))
}

#[derive(Deserialize)]
struct NewQuery {
    kind: Option<String>,
    #[serde(default)]
    language: Language,
}

async fn new(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(query): Query<NewQuery>,
) -> AppResult<Markup> {
    require_admin(&user)?;
    let ai_ready = ai_ready(&state).await?;
    let library = query.kind.as_deref() == Some(automations::KIND_LIBRARY);
    let editor = views::automations::Editor {
        source: automations::example(query.language, library),
        language: query.language,
        enabled: !library,
        library,
        ai_ready,
        ..views::automations::Editor::default()
    };
    render_editor(&state, &user, &editor).await
}

async fn edit(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(automation_id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Markup> {
    require_admin(&user)?;
    let (automation, runs, versions, ai_ready, saved, libraries) = state
        .db
        .call(move |conn| {
            let automation = store::automation(conn, automation_id)?.ok_or(AppError::NotFound)?;
            // Only Morrow can tell what a script may do, and needs the
            // libraries for that.
            let libraries = match automation.language {
                Language::Lua => Libraries::default(),
                Language::Morrow => Libraries::from_automations(&store::automations(conn)?),
            };
            Ok((
                automation,
                store::automation_runs(conn, automation_id, SHOWN_RUNS)?,
                store::automation_versions(conn, automation_id)?,
                ai::configured(conn)?,
                store::automation_setting_values(conn, automation_id)?,
                libraries,
            ))
        })
        .await?;
    let triggers = state.automations.triggers().remove(&automation_id);
    let permissions = match automation.language {
        Language::Lua => None,
        Language::Morrow => {
            let (source, libraries) = (automation.source.clone(), libraries);
            tokio::task::spawn_blocking(move || {
                automations::morrow::check::permissions(&source, &libraries)
            })
            .await
            .map_err(AppError::internal)?
        }
    };
    let hook_url = format!(
        "{}/hooks/automations/{}",
        base_url(&state, &headers),
        automation.hook_token
    );
    let editor = views::automations::Editor {
        id: Some(automation.id),
        name: &automation.name,
        source: &automation.source,
        enabled: automation.enabled,
        last_error: automation.last_error.as_deref(),
        form_error: None,
        hook_url: Some(&hook_url),
        runs: &runs,
        versions: &versions,
        ai_ready,
        library: automation.kind == automations::KIND_LIBRARY,
        language: automation.language,
        triggers: triggers.as_ref(),
        permissions: permissions.as_deref(),
        settings: Some(views::automations::SettingsView {
            declared: &automation.settings,
            saved: &saved,
        }),
    };
    render_editor(&state, &user, &editor).await
}

#[derive(Deserialize)]
struct AutomationForm {
    name: String,
    source: String,
    enabled: Option<String>,
    /// Only read when creating.
    kind: Option<String>,
    /// Only read when creating.
    #[serde(default)]
    language: Language,
}

/// A change to an automation, from the editor, a restore, or MCP.
pub struct Change {
    pub id: Option<i64>,
    pub name: String,
    pub source: String,
    /// `None` keeps an existing automation's switch; new ones start off.
    pub enabled: Option<bool>,
    /// Only used when creating.
    pub kind: String,
    /// Only used when creating; an automation keeps its language.
    pub language: Language,
    pub user_id: i64,
    pub saved_with: String,
}

/// Checks and saves a change, then restarts the automations. Returns the
/// automation's id, or why the change was refused.
pub async fn apply_change(state: &AppState, change: Change) -> AppResult<Result<i64, String>> {
    let saved = save_change(state, change).await?;
    if saved.is_ok() {
        state.automations.reload(state).await?;
    }
    Ok(saved)
}

/// Checks and saves a change without restarting the automations.
async fn save_change(state: &AppState, change: Change) -> AppResult<Result<i64, String>> {
    let name: String = change.name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Ok(Err("Give the automation a name.".to_owned()));
    }
    if change.source.len() > automations::MAX_SOURCE_BYTES {
        return Ok(Err("Keep the script under 100 kB.".to_owned()));
    }
    let now = now_ms();
    state
        .db
        .call(move |conn| {
            let (kind, language, enabled, declared) = match change.id {
                Some(id) => {
                    let current = store::automation(conn, id)?.ok_or(AppError::NotFound)?;
                    (
                        current.kind,
                        current.language,
                        change.enabled.unwrap_or(current.enabled),
                        current.settings,
                    )
                }
                None if change.kind == automations::KIND_LIBRARY => {
                    (change.kind, change.language, false, Vec::new())
                }
                None => (
                    automations::KIND_AUTOMATION.to_owned(),
                    change.language,
                    change.enabled.unwrap_or(false),
                    Vec::new(),
                ),
            };
            // A switched-on automation needs the settings it requires.
            if enabled
                && kind == automations::KIND_AUTOMATION
                && let Some(id) = change.id
                && let Some(missing) =
                    settings::missing_required(&declared, &store::automation_setting_values(conn, id)?)
                        .first()
            {
                return Ok(Err(format!(
                    "{name} needs a value for {missing} before it can be switched on. Set it on the automation's page."
                )));
            }
            if kind == automations::KIND_LIBRARY {
                if !automations::valid_library_name(language, &name) {
                    return Ok(Err(
                        "Name libraries with lowercase letters, digits and underscores, starting with a letter, such as github_api. A Morrow library can't be called sideporch, script or std.".to_owned(),
                    ));
                }
                if store::library_name_taken(conn, &name, change.id)? {
                    return Ok(Err(format!("There is already a library named {name}.")));
                }
            }
            Ok(Ok(store::save_automation(
                conn,
                change.id,
                &AutomationEdit {
                    name: &name,
                    source: &change.source,
                    // Libraries never run on their own.
                    enabled: enabled && kind != automations::KIND_LIBRARY,
                    user_id: change.user_id,
                    saved_with: &change.saved_with,
                    kind: &kind,
                    language,
                },
                now,
            )?))
        })
        .await
}

async fn save(
    state: &AppState,
    user: &CurrentUser,
    id: Option<i64>,
    form: AutomationForm,
) -> AppResult<Response> {
    require_admin(user)?;
    let enabled = form.enabled.is_some();
    let library = form.kind.as_deref() == Some(automations::KIND_LIBRARY);
    let change = Change {
        id,
        name: form.name.clone(),
        source: form.source.clone(),
        enabled: Some(enabled),
        kind: form
            .kind
            .clone()
            .unwrap_or_else(|| automations::KIND_AUTOMATION.to_owned()),
        language: form.language,
        user_id: user.id,
        saved_with: "editor".to_owned(),
    };
    match apply_change(state, change).await? {
        Ok(saved) => Ok(Redirect::to(&format!("/automations/{saved}")).into_response()),
        Err(error) => {
            let current = match id {
                Some(id) => {
                    state
                        .db
                        .call(move |conn| store::automation(conn, id))
                        .await?
                }
                None => None,
            };
            let (library, language) = current.map_or((library, form.language), |automation| {
                (
                    automation.kind == automations::KIND_LIBRARY,
                    automation.language,
                )
            });
            let editor = views::automations::Editor {
                id,
                name: &form.name,
                source: &form.source,
                enabled,
                library,
                language,
                form_error: Some(&error),
                ai_ready: ai_ready(state).await?,
                ..views::automations::Editor::default()
            };
            let page = render_editor(state, user, &editor).await?;
            Ok((StatusCode::BAD_REQUEST, page).into_response())
        }
    }
}

async fn create(
    user: CurrentUser,
    State(state): State<AppState>,
    Form(form): Form<AutomationForm>,
) -> AppResult<Response> {
    save(&state, &user, None, form).await
}

async fn update(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(automation_id): Path<i64>,
    Form(form): Form<AutomationForm>,
) -> AppResult<Response> {
    save(&state, &user, Some(automation_id), form).await
}

/// Saves the values of an automation's declared settings from its page.
/// A switched-on automation can't be left without one it requires.
async fn save_settings(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(automation_id): Path<i64>,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    require_admin(&user)?;
    let saved = state
        .db
        .call(move |conn| {
            let automation = store::automation(conn, automation_id)?.ok_or(AppError::NotFound)?;
            let mut saved = store::automation_setting_values(conn, automation_id)?;
            let mut changes = Vec::new();
            for declaration in &automation.settings {
                let field = format!("setting_{}", declaration.name);
                let value = if declaration.kind == "boolean" {
                    let flag = if form.contains_key(&field) {
                        "true"
                    } else {
                        "false"
                    };
                    Some(flag.to_owned())
                } else {
                    let text = form.get(&field).map_or("", |value| value.trim());
                    if text.is_empty() {
                        None
                    } else {
                        match settings::check_value(declaration, text) {
                            Ok(value) => Some(value),
                            Err(error) => return Ok(Err(error)),
                        }
                    }
                };
                if let Some(channel) = value.as_deref().filter(|_| declaration.kind == "channel")
                    && store::public_channel_id(conn, channel)?.is_none()
                {
                    return Ok(Err(format!(
                        "#{channel} isn't a public channel. A channel setting can only name a public channel."
                    )));
                }
                match &value {
                    Some(value) => saved.insert(declaration.name.clone(), value.clone()),
                    None => saved.remove(&declaration.name),
                };
                changes.push((declaration.name.clone(), value));
            }
            if automation.enabled
                && let Some(missing) = settings::missing_required(&automation.settings, &saved).first()
            {
                return Ok(Err(format!(
                    "{missing} is required while {} is switched on. Switch the automation off before clearing it.",
                    automation.name
                )));
            }
            store::save_automation_settings(conn, automation_id, &changes)?;
            Ok(Ok(()))
        })
        .await?;
    match saved {
        Ok(()) => {
            state.automations.reload(&state).await?;
            Ok(Redirect::to(&format!("/automations/{automation_id}")).into_response())
        }
        Err(error) => Err(AppError::bad_request(error)),
    }
}

async fn delete(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(automation_id): Path<i64>,
) -> AppResult<Response> {
    require_admin(&user)?;
    state
        .db
        .call(move |conn| store::delete_automation(conn, automation_id))
        .await?;
    state.automations.reload(&state).await?;
    Ok(Redirect::to("/automations").into_response())
}

/// Saves an earlier version of an automation's script as its newest.
pub async fn restore_version(
    state: &AppState,
    automation_id: i64,
    version_id: i64,
    user_id: i64,
    saved_with: &str,
) -> AppResult<()> {
    let (automation, version) = state
        .db
        .call(move |conn| {
            let automation = store::automation(conn, automation_id)?.ok_or(AppError::NotFound)?;
            let version = store::automation_versions(conn, automation_id)?
                .into_iter()
                .find(|version| version.id == version_id)
                .ok_or(AppError::NotFound)?;
            Ok((automation, version))
        })
        .await?;
    apply_change(
        state,
        Change {
            id: Some(automation_id),
            name: automation.name,
            source: version.source,
            enabled: None,
            kind: automation.kind,
            language: automation.language,
            user_id,
            saved_with: saved_with.to_owned(),
        },
    )
    .await?
    .map_err(AppError::bad_request)?;
    Ok(())
}

async fn restore(
    user: CurrentUser,
    State(state): State<AppState>,
    Path((automation_id, version_id)): Path<(i64, i64)>,
) -> AppResult<Response> {
    require_admin(&user)?;
    restore_version(&state, automation_id, version_id, user.id, "restore").await?;
    Ok(Redirect::to(&format!("/automations/{automation_id}")).into_response())
}

async fn new_hook_token(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(automation_id): Path<i64>,
) -> AppResult<Response> {
    require_admin(&user)?;
    state
        .db
        .call(move |conn| {
            store::automation(conn, automation_id)?.ok_or(AppError::NotFound)?;
            store::new_hook_token(conn, automation_id)
        })
        .await?;
    Ok(Redirect::to(&format!("/automations/{automation_id}#webhook")).into_response())
}

// The editor's JSON endpoints

#[derive(Deserialize)]
struct SourceInput {
    source: String,
    #[serde(default)]
    language: Language,
}

fn check_size(source: &str) -> AppResult<()> {
    if source.len() > automations::MAX_SOURCE_BYTES {
        return Err(AppError::bad_request("The script is larger than 100 kB."));
    }
    Ok(())
}

#[derive(Serialize)]
struct LintOutput {
    diagnostics: Vec<tooling::Diagnostic>,
}

async fn lint(
    user: CurrentUser,
    State(state): State<AppState>,
    Json(input): Json<SourceInput>,
) -> AppResult<Json<LintOutput>> {
    require_admin(&user)?;
    check_size(&input.source)?;
    Ok(Json(LintOutput {
        diagnostics: run_lint(&state, input.language, input.source).await?,
    }))
}

/// Lints `source` with the libraries it may import. Lua is linted by
/// itself, so its libraries aren't read.
pub async fn run_lint(
    state: &AppState,
    language: Language,
    source: String,
) -> AppResult<Vec<tooling::Diagnostic>> {
    let libraries = match language {
        Language::Lua => Libraries::default(),
        Language::Morrow => {
            state
                .db
                .call(|conn| Ok(Libraries::from_automations(&store::automations(conn)?)))
                .await?
        }
    };
    tokio::task::spawn_blocking(move || tooling::lint(language, &source, &libraries))
        .await
        .map_err(AppError::internal)
}

#[derive(Serialize)]
struct FormatOutput {
    source: Option<String>,
    diagnostics: Vec<tooling::Diagnostic>,
}

async fn format(
    user: CurrentUser,
    Json(input): Json<SourceInput>,
) -> AppResult<Json<FormatOutput>> {
    require_admin(&user)?;
    check_size(&input.source)?;
    let result =
        tokio::task::spawn_blocking(move || tooling::format(input.language, &input.source))
            .await
            .map_err(AppError::internal)?;
    Ok(Json(match result {
        Ok(source) => FormatOutput {
            source: Some(source),
            diagnostics: Vec::new(),
        },
        Err(diagnostics) => FormatOutput {
            source: None,
            diagnostics,
        },
    }))
}

#[derive(Deserialize)]
struct TestInput {
    source: String,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    name: String,
    /// Uses this automation's saved data, without changing it.
    automation_id: Option<i64>,
    trigger: TestTrigger,
    /// Whether HTTP requests really go out.
    #[serde(default = "yes")]
    http: bool,
}

const fn yes() -> bool {
    true
}

async fn test(
    user: CurrentUser,
    State(state): State<AppState>,
    Json(input): Json<TestInput>,
) -> AppResult<Json<automations::TestReport>> {
    require_admin(&user)?;
    check_size(&input.source)?;
    Ok(Json(
        run_test(
            &state,
            input.automation_id,
            input.name,
            (input.language, input.source),
            input.trigger,
            input.http,
        )
        .await?,
    ))
}

/// Dry-runs `source`, with the saved data of `automation_id` if given.
/// HTTP requests go out when `http` is set.
pub async fn run_test(
    state: &AppState,
    automation_id: Option<i64>,
    name: String,
    (language, source): (Language, String),
    trigger: TestTrigger,
    http: bool,
) -> AppResult<automations::TestReport> {
    let vault = std::sync::Arc::clone(&state.vault);
    let context = state
        .db
        .call(move |conn| automations::TestContext::load(conn, &vault, automation_id, http))
        .await?;
    let name = if name.trim().is_empty() {
        "Automation".to_owned()
    } else {
        name
    };
    tokio::task::spawn_blocking(move || {
        automations::test(&name, language, &source, context, &trigger)
    })
    .await
    .map_err(AppError::internal)
}

async fn ai_ready(state: &AppState) -> AppResult<bool> {
    state.db.call(|conn| ai::configured(conn)).await
}

#[derive(Deserialize)]
struct AiInput {
    prompt: String,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    source: String,
    #[serde(default)]
    name: String,
    /// `library` when writing a library.
    kind: Option<String>,
    automation_id: Option<i64>,
}

async fn write_with_ai(
    user: CurrentUser,
    State(state): State<AppState>,
    Json(input): Json<AiInput>,
) -> AppResult<Json<ai::Draft>> {
    require_admin(&user)?;
    check_size(&input.source)?;
    let prompt = input.prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > 4_000 {
        return Err(AppError::bad_request(
            "Describe what the script should do, in up to 4,000 characters.",
        ));
    }
    let vault = std::sync::Arc::clone(&state.vault);
    let editing = input.automation_id;
    let (provider, channels, automations) = state
        .db
        .call(move |conn| {
            Ok((
                ai::provider(conn, &vault)?,
                store::public_channel_names(conn)?,
                store::automations(conn)?,
            ))
        })
        .await?;
    let provider =
        provider.ok_or_else(|| AppError::bad_request("No AI provider is connected yet."))?;
    let libraries = Libraries::from_automations(
        automations
            .iter()
            .filter(|automation| Some(automation.id) != editing),
    );
    let request = ai::ScriptRequest {
        prompt: prompt.to_owned(),
        language: input.language,
        name: input.name,
        source: input.source,
        channels,
        libraries,
        library: input.kind.as_deref() == Some(automations::KIND_LIBRARY),
    };
    Ok(Json(
        ai::write_script(&state.ai, &provider, &request).await?,
    ))
}

// Automation webhooks

async fn hook(
    State(state): State<AppState>,
    Path(token): Path<String>,
    method: Method,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    answer_hook(
        &state,
        &token,
        String::new(),
        method,
        query,
        &headers,
        &body,
    )
    .await
}

async fn hook_path(
    State(state): State<AppState>,
    Path((token, path)): Path<(String, String)>,
    method: Method,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    answer_hook(
        &state,
        &token,
        format!("/{path}"),
        method,
        query,
        &headers,
        &body,
    )
    .await
}

async fn answer_hook(
    state: &AppState,
    token: &str,
    path: String,
    method: Method,
    query: Vec<(String, String)>,
    headers: &HeaderMap,
    body: &[u8],
) -> Response {
    let lookup = token.to_owned();
    let found = state
        .db
        .call(move |conn| store::automation_by_hook_token(conn, &lookup))
        .await;
    let automation_id = match found {
        Ok(Some(id)) => id,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, "No automation has this webhook URL.").into_response();
        }
        Err(error) => return error.into_response(),
    };
    let request = WebhookRequest {
        method: method.to_string(),
        path,
        query,
        headers: headers
            .iter()
            // The session cookie is none of the script's business.
            .filter(|(name, _)| *name != header::COOKIE)
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect(),
        body: String::from_utf8_lossy(body).into_owned(),
    };
    let response = state.automations.webhook(automation_id, request).await;
    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::OK);
    let content_type = HeaderValue::from_str(&response.content_type)
        .unwrap_or(HeaderValue::from_static("text/plain; charset=utf-8"));
    (
        status,
        [(header::CONTENT_TYPE, content_type)],
        response.body,
    )
        .into_response()
}
