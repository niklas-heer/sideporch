//! Exporting automations to a file, and importing them from one after a
//! preview. Imported automations start switched off.

use std::collections::{BTreeSet, HashMap};

use axum::{
    Form, Router,
    extract::{Multipart, RawQuery, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use serde::Deserialize;

use super::{Change, require_admin, save_change};
use crate::{
    AppState,
    auth::CurrentUser,
    automations::{
        self,
        bundle::{self, Action, Bundle, Plan},
        catalogue, http,
    },
    error::{AppError, AppResult},
    routes::shell_data,
    secrets, store,
    views::{self, Shell},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/automations/export", get(export))
        .route("/automations/import", get(import_form).post(preview))
        .route("/automations/import/url", post(preview_url))
        .route("/automations/import/confirm", post(confirm))
}

#[derive(Deserialize)]
struct UrlForm {
    url: String,
}

/// Downloads a file from a web address and shows what importing it would
/// do. Like a file, it is imported only after the preview, switched off.
async fn preview_url(
    user: CurrentUser,
    State(state): State<AppState>,
    Form(form): Form<UrlForm>,
) -> AppResult<Response> {
    require_admin(&user)?;
    let url = form.url.trim().to_owned();
    let allow_private = state
        .db
        .call(|conn| automations::Settings::load(conn))
        .await?
        .allow_private_network;
    match http::download(allow_private, &url, bundle::MAX_BYTES).await {
        Ok(body) => {
            let text = String::from_utf8_lossy(&body).into_owned();
            let sha256 = catalogue::sha256_hex(&body);
            let origin = views::automations::Origin {
                url: &url,
                signed: false,
                version: None,
                sha256: &sha256,
                update: installed_from(&state, &url).await?,
            };
            show_preview(&state, &user, &text, Some(&origin)).await
        }
        Err(error) => {
            let page = render_import(
                &state,
                &user,
                Some(&format!("Couldn't import from {url}: {error}.")),
            )
            .await?;
            Ok((StatusCode::BAD_REQUEST, page).into_response())
        }
    }
}

/// `/automations/export?id=1&id=2` exports those; without ids, everything.
async fn export(
    user: CurrentUser,
    State(state): State<AppState>,
    RawQuery(query): RawQuery,
) -> AppResult<Response> {
    require_admin(&user)?;
    let chosen: Vec<i64> = query
        .unwrap_or_default()
        .split('&')
        .filter_map(|pair| pair.strip_prefix("id="))
        .filter_map(|id| id.parse().ok())
        .collect();
    let all = state.db.call(|conn| store::automations(conn)).await?;
    let bundle = bundle::export(&all, &chosen);
    if bundle.items.is_empty() {
        return Err(AppError::bad_request(
            "There are no automations to export yet.",
        ));
    }
    let json = serde_json::to_string_pretty(&bundle).map_err(AppError::internal)?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        bundle::file_name(&bundle.items)
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_owned()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        json,
    )
        .into_response())
}

async fn render_import(
    state: &AppState,
    user: &CurrentUser,
    error: Option<&str>,
) -> AppResult<maud::Markup> {
    let sidebar = shell_data(state, user.id).await?;
    let shell = Shell {
        user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::automations::import_page(&shell, error))
}

async fn import_form(user: CurrentUser, State(state): State<AppState>) -> AppResult<maud::Markup> {
    require_admin(&user)?;
    render_import(&state, &user, None).await
}

/// The file's items, checked against the automations and secrets here.
pub async fn plans(state: &AppState, bundle: Bundle) -> AppResult<(Bundle, Vec<Plan>)> {
    state
        .db
        .call(move |conn| {
            let here = store::automations(conn)?;
            let secrets: BTreeSet<String> = secrets::list(conn)?
                .into_iter()
                .map(|secret| secret.name)
                .collect();
            let plans = bundle::plan(&bundle, &here, &secrets);
            Ok((bundle, plans))
        })
        .await
}

/// Reads an uploaded or pasted file and shows what importing it would do.
async fn preview(
    user: CurrentUser,
    State(state): State<AppState>,
    mut form: Multipart,
) -> AppResult<Response> {
    require_admin(&user)?;
    let mut text = String::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|error| AppError::bad_request(error.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        let value = field
            .bytes()
            .await
            .map_err(|error| AppError::bad_request(error.body_text()))?;
        // An uploaded file wins over pasted text.
        if (name == "file" || (name == "bundle" && text.trim().is_empty())) && !value.is_empty() {
            text = String::from_utf8_lossy(&value).into_owned();
        }
    }
    show_preview(&state, &user, &text, None).await
}

/// Whether an automation here was installed from `url`.
pub async fn installed_from(state: &AppState, url: &str) -> AppResult<bool> {
    let url = url.to_owned();
    state
        .db
        .call(move |conn| {
            Ok(store::automation_origins(conn)?
                .values()
                .any(|origin| origin.url == url))
        })
        .await
}

/// Checks `text` as a bundle and renders what importing it would do. `origin`
/// says where it was downloaded from, and whether Sideporch checked it.
pub async fn show_preview(
    state: &AppState,
    user: &CurrentUser,
    text: &str,
    origin: Option<&views::automations::Origin<'_>>,
) -> AppResult<Response> {
    let bundle = match bundle::parse(text) {
        Ok(bundle) => bundle,
        Err(error) => {
            let page = render_import(state, user, Some(&error)).await?;
            return Ok((StatusCode::BAD_REQUEST, page).into_response());
        }
    };
    let (bundle, plans) = plans(state, bundle).await?;
    let json = serde_json::to_string(&bundle).map_err(AppError::internal)?;
    let sidebar = shell_data(state, user.id).await?;
    let shell = Shell {
        user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::automations::import_preview(&shell, &json, &bundle, &plans, origin).into_response())
}

/// Imports the items as chosen in the preview, switched off.
async fn confirm(
    user: CurrentUser,
    State(state): State<AppState>,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    require_admin(&user)?;
    let bundle = bundle::parse(form.get("bundle").map_or("", String::as_str))
        .map_err(AppError::bad_request)?;
    let (_, plans) = plans(&state, bundle).await?;
    let actions: Vec<Action> = (0..plans.len())
        .map(|index| {
            form.get(&format!("action_{index}"))
                .and_then(|key| Action::from_key(key))
                .unwrap_or(Action::Skip)
        })
        .collect();
    // A file from the web or the store has to be confirmed when unsigned.
    if form.get("trust").map(String::as_str) == Some("unsigned")
        && !form.contains_key("confirm_unsigned")
    {
        return Err(AppError::bad_request(
            "Tick the box to confirm you want to install this unsigned automation. Nothing was added.",
        ));
    }
    let imported = import(&state, plans, &actions, user.id, "import")
        .await?
        .map_err(AppError::bad_request)?;
    // Automations from the store or a web address remember where they came from.
    let origin = form
        .get("origin_url")
        .filter(|url| !url.is_empty())
        .map(|url| store::AutomationOrigin {
            url: url.clone(),
            version: form
                .get("origin_version")
                .filter(|version| !version.is_empty())
                .cloned(),
            sha256: form
                .get("origin_sha256")
                .filter(|sha256| !sha256.is_empty())
                .cloned(),
        });
    if let Some(origin) = origin {
        let ids: Vec<i64> = imported.iter().map(|item| item.id).collect();
        state
            .db
            .call(move |conn| {
                for id in ids {
                    store::set_automation_origin(conn, id, &origin)?;
                }
                Ok(())
            })
            .await?;
    }
    Ok(Redirect::to(&format!("/automations?imported={}", imported.len())).into_response())
}

/// One item an import added or replaced.
pub struct Imported {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub action: Action,
}

/// Takes `actions[i]` for `plans[i]`, switched off, then restarts the
/// automations once. Refuses an action the item doesn't allow, such as
/// replacing something that isn't there, when the server changed since the
/// preview.
pub async fn import(
    state: &AppState,
    plans: Vec<Plan>,
    actions: &[Action],
    user_id: i64,
    saved_with: &str,
) -> AppResult<Result<Vec<Imported>, String>> {
    for (plan, action) in plans.iter().zip(actions) {
        if !plan.allows(*action) {
            return Ok(Err(format!(
                "{} can't be {}: automations here changed since the preview, or the choice doesn't fit it. Its choices are {}.",
                plan.item.name,
                match action {
                    Action::Import => "imported as new",
                    Action::Replace => "replaced",
                    Action::Copy => "imported as a copy",
                    Action::Skip => "skipped",
                },
                plan.choices()
                    .iter()
                    .map(|choice| choice.key())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    let mut imported = Vec::new();
    for (plan, action) in plans.into_iter().zip(actions.iter().copied()) {
        if action == Action::Skip {
            continue;
        }
        let name = if action == Action::Copy {
            let here = state.db.call(|conn| store::automations(conn)).await?;
            bundle::copy_name(&plan.item.name, &here)
        } else {
            plan.item.name.clone()
        };
        let declarations = plan.item.settings.clone();
        let change = Change {
            id: if action == Action::Replace {
                plan.existing
            } else {
                None
            },
            name: name.clone(),
            source: plan.item.source,
            enabled: Some(false),
            kind: plan.item.kind.clone(),
            language: plan.item.language,
            user_id,
            saved_with: saved_with.to_owned(),
        };
        match save_change(state, change).await? {
            Ok(id) => {
                // The file's settings replace the ones this automation had.
                state
                    .db
                    .call(move |conn| store::set_automation_declarations(conn, id, &declarations))
                    .await?;
                imported.push(Imported {
                    id,
                    name,
                    kind: plan.item.kind,
                    action,
                });
            }
            Err(error) => {
                state.automations.reload(state).await?;
                return Ok(Err(error));
            }
        }
    }
    state.automations.reload(state).await?;
    Ok(Ok(imported))
}
