// Tests fail by panicking, so their helpers may unwrap, index and slice.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects
)]

//! The automation workbench: linting, formatting and test runs from the
//! editor, reaction and webhook triggers, version history, the MCP server,
//! and AI help, driven through a real server.

mod common;

use std::sync::{Arc, Mutex};

use axum::{Json, Router, http::HeaderMap, routing::post};
use common::{Browser, admin, between, home_channel, invite, location, start};
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn post_json(browser: &Browser, path: &str, body: &Value) -> reqwest::Response {
    browser
        .client
        .post(browser.url(path))
        .header("cookie", &browser.cookie)
        .json(body)
        .send()
        .await
        .unwrap()
}

async fn json_ok(browser: &Browser, path: &str, body: &Value) -> Value {
    let response = post_json(browser, path, body).await;
    assert_eq!(response.status(), StatusCode::OK, "POST {path}");
    response.json().await.unwrap()
}

async fn save(admin: &Browser, name: &str, source: &str) -> String {
    let response = admin
        .post(
            "/automations",
            &[("name", name), ("source", source), ("enabled", "on")],
        )
        .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    location(&response)
}

fn unescape(html: &str) -> String {
    html.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[tokio::test]
async fn a_quick_test_run_says_how_long_it_took() {
    let server = start().await;
    let admin = admin(&server).await;
    let report = json_ok(
        &admin,
        "/automations/test",
        &json!({
            "source": "sideporch.on_message(function(msg) print('heard', msg.text) end)",
            "trigger": { "kind": "message", "text": "hi", "channel": "general" }
        }),
    )
    .await;
    assert_eq!(report["called"], 1, "{report}");
    // A handler this short runs in microseconds; the editor shows the
    // report's own wording, which never rounds that down to "0.0 ms".
    let took = report["duration"].as_str().unwrap();
    let (number, unit) = took.split_once(' ').unwrap();
    assert!(
        matches!(unit, "µs" | "ms") && number.parse::<f64>().unwrap() > 0.0,
        "{took}"
    );
    assert!(report["duration_ms"].as_f64().unwrap() > 0.0);
}

#[tokio::test]
async fn the_editor_lints_formats_and_test_runs_scripts() {
    let server = start().await;
    let admin = admin(&server).await;

    let lint = json_ok(
        &admin,
        "/automations/lint",
        &json!({ "source": "local unused = os.time()\nsideporch.pots('general', 'hi')" }),
    )
    .await;
    let codes: Vec<&str> = lint["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"unused_variable"), "{lint}");
    assert!(codes.contains(&"undefined_variable"), "{lint}");
    assert!(codes.contains(&"incorrect_standard_library_use"), "{lint}");
    let os = lint["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "undefined_variable")
        .unwrap();
    assert_eq!(
        (os["line"].as_i64(), os["column"].as_i64()),
        (Some(1), Some(16))
    );
    assert!(os["message"].as_str().unwrap().contains("sandbox"));

    let formatted = json_ok(
        &admin,
        "/automations/format",
        &json!({ "source": "if true then print('x') end" }),
    )
    .await;
    assert_eq!(formatted["source"], "if true then\n  print(\"x\")\nend\n");
    let broken = json_ok(
        &admin,
        "/automations/format",
        &json!({ "source": "if then" }),
    )
    .await;
    assert!(broken["source"].is_null());
    assert_eq!(broken["diagnostics"][0]["code"], "syntax");

    let report = json_ok(
        &admin,
        "/automations/test",
        &json!({
            "source": "sideporch.on_message(function(msg)\n  print('heard', msg.text)\n  if msg.text == '!ping' then sideporch.reply(msg, 'pong') end\nend)",
            "trigger": { "kind": "message", "text": "!ping", "channel": "general" }
        }),
    )
    .await;
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["called"], 1);
    assert_eq!(
        report["log"],
        json!(["heard\t!ping", "→ post in #general (thread 1): pong"])
    );

    let failing = json_ok(
        &admin,
        "/automations/test",
        &json!({
            "source": "sideporch.on_webhook(function(req)\n  return req.json.missing.field\nend)",
            "trigger": { "kind": "webhook", "body": "{}" }
        }),
    )
    .await;
    assert_eq!(failing["ok"], false);
    assert!(
        failing["error"].as_str().unwrap().starts_with("line 2: "),
        "{failing}"
    );

    // Nothing was saved, and people who aren't admins get no access.
    assert!(
        admin
            .page("/automations")
            .await
            .contains("No automations yet")
    );
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    for path in [
        "/automations/lint",
        "/automations/format",
        "/automations/test",
    ] {
        let response = post_json(&member, path, &json!({ "source": "" })).await;
        assert!(
            [StatusCode::FORBIDDEN, StatusCode::UNPROCESSABLE_ENTITY].contains(&response.status()),
            "{path}"
        );
    }
    assert_eq!(
        post_json(
            &member,
            "/automations/lint",
            &json!({ "source": "print(1)" })
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn automations_react_to_reactions() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let path = save(
        &admin,
        "Cheerleader",
        r#"sideporch.on_reaction(function(e)
  if e.added and e.emoji == "tada" then
    sideporch.react(e.message, "eyes")
    sideporch.reply(e.message, e.user .. " cheered for " .. e.message.author)
  end
end)"#,
    )
    .await;

    assert_eq!(
        admin.send(general, "We shipped it", None).await,
        StatusCode::NO_CONTENT
    );
    let page = admin.page(&format!("/c/{general}")).await;
    let message = common::last_message_id(&page);
    let response = admin
        .post(
            &format!("/c/{general}/m/{message}/reactions"),
            &[("emoji", "tada")],
        )
        .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

    let thread = admin
        .wait_for(
            &format!("/c/{general}/t/{message}"),
            "Ada Admin cheered for Ada Admin",
        )
        .await;
    // The automation's reaction shows up next to the person's.
    assert!(
        thread.contains("Cheerleader reacted with :eyes:"),
        "{thread}"
    );
    assert!(thread.contains("Ada Admin reacted with :tada:"));

    // Removing a reaction is an event too, but this script ignores it.
    admin
        .post(
            &format!("/c/{general}/m/{message}/reactions"),
            &[("emoji", "tada")],
        )
        .await;
    let editor = admin.wait_for(&path, "→ react :eyes: to message").await;
    assert!(editor.contains(">reaction_added<"));
}

#[tokio::test]
async fn automations_answer_their_webhook() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let path = save(
        &admin,
        "Deploy bot",
        r#"sideporch.on_webhook(function(req)
  if req.method ~= "POST" then
    return { status = 405, body = "POST only" }
  end
  local service = req.json and req.json.service or "something"
  sideporch.post("general", "Deploying **" .. service .. "** (" .. req.path .. ", token " .. tostring(req.headers["x-token"]) .. ")")
  return { json = { ok = true, service = service } }
end)"#,
    )
    .await;
    let editor = admin.page(&path).await;
    let url = between(&editor, "curl -X POST ", " ").to_owned();
    assert!(url.contains("/hooks/automations/"), "{url}");

    let client = reqwest::Client::new();
    let response = client
        .post(format!("{url}/deploy"))
        .header("x-token", "s3cret")
        .json(&json!({ "service": "garden" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/json");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({ "ok": true, "service": "garden" })
    );
    admin
        .wait_for(
            &format!("/c/{general}"),
            "Deploying <strong>garden</strong> (/deploy, token s3cret)",
        )
        .await;

    let wrong = client.get(&url).send().await.unwrap();
    assert_eq!(wrong.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(wrong.text().await.unwrap(), "POST only");

    // Each request lands in the run log.
    let editor = admin.page(&path).await;
    assert!(editor.contains("POST /deploy"));
    assert!(editor.contains("GET /"));

    // A new URL replaces the old one.
    let rotated = admin.post(&format!("{path}/webhook-token"), &[]).await;
    assert_eq!(rotated.status(), StatusCode::SEE_OTHER);
    let old = client.post(&url).send().await.unwrap();
    assert_eq!(old.status(), StatusCode::NOT_FOUND);

    // Scripts without a handler, or switched off, say so.
    let quiet = save(&admin, "Quiet", "-- nothing").await;
    let quiet_url = between(&admin.page(&quiet).await, "curl -X POST ", " ").to_owned();
    assert_eq!(
        client.post(&quiet_url).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    admin
        .post(&quiet, &[("name", "Quiet"), ("source", "-- nothing")])
        .await;
    assert_eq!(
        client.post(&quiet_url).send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn saves_keep_a_history_that_can_be_restored() {
    let server = start().await;
    let admin = admin(&server).await;
    let path = save(&admin, "Greeter", "print('first')").await;
    admin
        .post(
            &path,
            &[
                ("name", "Greeter"),
                ("source", "print('second')"),
                ("enabled", "on"),
            ],
        )
        .await;
    let page = unescape(&admin.page(&path).await);
    assert!(page.contains("print('second')"));
    let history = between(&page, "Every saved version", "What scripts can do");
    assert_eq!(history.matches("with editor").count(), 2);
    let first = between(history, "print('first')", "Restore this version");
    let restore = between(first, "action=\"", "\"").to_owned();
    assert!(restore.ends_with("/restore"), "{restore}");
    assert_eq!(
        admin.post(&restore, &[]).await.status(),
        StatusCode::SEE_OTHER
    );
    let page = unescape(&admin.page(&path).await);
    assert!(between(&page, "<textarea", "</textarea>").contains("print('first')"));
    assert!(page.contains("with restore"));
}

/// Creates an MCP token on the settings page and returns it.
async fn mcp_token(admin: &Browser) -> String {
    let response = admin
        .post("/settings/mcp/tokens", &[("name", "Test agent")])
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let page = response.text().await.unwrap();
    format!("sp_{}", between(&page, "data-copy=\"sp_", "\""))
}

async fn rpc(base: &str, token: &str, method: &str, params: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .bearer_auth(token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

async fn call(base: &str, token: &str, tool: &str, arguments: Value) -> Value {
    rpc(
        base,
        token,
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
    )
    .await["result"]
        .clone()
}

#[tokio::test]
async fn agents_connect_over_mcp() {
    let server = start().await;
    let admin = admin(&server).await;
    let base = &server.base;

    let anonymous = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    let token = mcp_token(&admin).await;
    let init = rpc(
        base,
        &token,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
    )
    .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("sideporch.on_reaction")
    );
    let notified = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .send()
        .await
        .unwrap();
    assert_eq!(notified.status(), StatusCode::ACCEPTED);

    let tools = rpc(base, &token, "tools/list", json!({})).await;
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for expected in [
        "lint_script",
        "test_automation",
        "save_automation",
        "list_runs",
    ] {
        assert!(names.contains(&expected), "{names:?}");
    }
}

#[tokio::test]
async fn agents_write_test_and_save_automations_over_mcp() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let base = &server.base;
    let token = mcp_token(&admin).await;

    // Broken scripts are refused.
    let refused = call(
        base,
        &token,
        "save_automation",
        json!({ "name": "Broken", "source": "sideporch.post(" }),
    )
    .await;
    assert_eq!(refused["isError"], true);
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("syntax")
    );

    let source = "-- Answers !ping\nsideporch.on_message(function(msg)\n  if msg.text == \"!ping\" then\n    sideporch.reply(msg, \"pong from MCP\")\n  end\nend)\n";
    let tested = call(
        base,
        &token,
        "test_automation",
        json!({ "source": source, "trigger": { "kind": "message", "text": "!ping" } }),
    )
    .await;
    assert_eq!(tested["structuredContent"]["ok"], true, "{tested}");

    let saved = call(
        base,
        &token,
        "save_automation",
        json!({ "name": "MCP pinger", "source": source }),
    )
    .await;
    let id = saved["structuredContent"]["id"].as_i64().unwrap();
    // New automations start switched off.
    assert_eq!(saved["structuredContent"]["enabled"], false);
    let listed = call(base, &token, "list_automations", json!({})).await;
    assert_eq!(
        listed["structuredContent"]["automations"][0]["name"],
        "MCP pinger"
    );

    let enabled = call(
        base,
        &token,
        "save_automation",
        json!({ "id": id, "name": "MCP pinger", "source": source, "enabled": true }),
    )
    .await;
    assert_eq!(enabled["structuredContent"]["enabled"], true);
    admin.send(general, "!ping", None).await;
    let ping = common::last_message_id(&admin.page(&format!("/c/{general}")).await);
    admin
        .wait_for(&format!("/c/{general}/t/{ping}"), "pong from MCP")
        .await;

    // The history names the token that saved it, and the token was used.
    let editor = admin.page(&format!("/automations/{id}")).await;
    assert!(editor.contains("with MCP: Test agent"), "{editor}");
    assert!(admin.page("/settings/mcp").await.contains("last used"));

    let deleted = call(base, &token, "delete_automation", json!({ "id": id })).await;
    assert_eq!(deleted["structuredContent"]["deleted"], id);
    let unknown = rpc(base, &token, "tools/call", json!({ "name": "nope" })).await;
    assert_eq!(unknown["error"]["code"], -32602);

    // Revoked tokens stop working.
    let settings = admin.page("/settings/mcp").await;
    let revoke = between(&settings, "action=\"/settings/mcp/tokens/", "\"");
    admin
        .post(&format!("/settings/mcp/tokens/{revoke}"), &[])
        .await;
    let revoked = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);
}

/// A fake chat completions API that answers with the queued replies and
/// records every request.
async fn fake_ai(replies: Vec<&'static str>) -> (String, Arc<Mutex<Vec<(HeaderMap, Value)>>>) {
    let seen: Arc<Mutex<Vec<(HeaderMap, Value)>>> = Arc::default();
    let replies = Arc::new(Mutex::new(replies));
    let record = Arc::clone(&seen);
    let queue = Arc::clone(&replies);
    let openai = move |headers: HeaderMap, Json(body): Json<Value>| {
        let record = Arc::clone(&record);
        let queue = Arc::clone(&queue);
        async move {
            record.lock().unwrap().push((headers, body));
            let reply = queue.lock().unwrap().remove(0);
            Json(json!({ "choices": [{ "message": { "role": "assistant", "content": reply } }] }))
        }
    };
    let record = Arc::clone(&seen);
    let queue = Arc::clone(&replies);
    let anthropic = move |headers: HeaderMap, Json(body): Json<Value>| {
        let record = Arc::clone(&record);
        let queue = Arc::clone(&queue);
        async move {
            record.lock().unwrap().push((headers, body));
            let reply = queue.lock().unwrap().remove(0);
            Json(json!({
                "stop_reason": "end_turn",
                "content": [{ "type": "thinking", "thinking": "" }, { "type": "text", "text": reply }]
            }))
        }
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(openai))
        .route("/v1/messages", post(anthropic));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

#[tokio::test]
async fn ai_writes_scripts_and_fixes_its_mistakes() {
    let server = start().await;
    let admin = admin(&server).await;
    let (ai, seen) = fake_ai(vec![
        "Here it is:\n```lua\nsideporch.on_message(function(msg)\n  sideporch.reply(msg, greeting)\nend)\n```",
        "Fixed.\n```lua\nsideporch.on_message(function(msg) if msg.text == \"hi\" then sideporch.reply(msg, \"hello\") end end)\n```\nIt answers hi.",
    ])
    .await;

    let editor = admin.page("/automations/new").await;
    assert!(editor.contains("No AI provider is connected yet"));
    let response = post_json(&admin, "/automations/ai", &json!({ "prompt": "greet" })).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let saved = admin
        .post(
            "/settings/ai",
            &[
                ("protocol", "openai"),
                ("base_url", &format!("{ai}/v1")),
                ("model", "local-coder"),
                ("api_key", "sk-test-1234"),
            ],
        )
        .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let settings = saved.text().await.unwrap();
    // The key is never shown again, only its end.
    assert!(!settings.contains("sk-test-1234"));
    assert!(settings.contains("ending in …1234"));
    assert!(
        admin
            .page("/automations/new")
            .await
            .contains("data-ai-form")
    );

    let draft = json_ok(
        &admin,
        "/automations/ai",
        &json!({ "prompt": "Answer hi with hello", "source": "", "name": "Greeter" }),
    )
    .await;
    assert_eq!(
        draft["source"],
        "sideporch.on_message(function(msg)\n  if msg.text == \"hi\" then\n    sideporch.reply(msg, \"hello\")\n  end\nend)\n"
    );
    assert_eq!(draft["explanation"], "Fixed. It answers hi.");
    assert_eq!(draft["diagnostics"], json!([]));

    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "one repair round");
    let (headers, first) = &requests[0];
    assert_eq!(headers["authorization"], "Bearer sk-test-1234");
    assert_eq!(first["model"], "local-coder");
    assert!(
        first["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("sideporch.on_webhook(handler)")
    );
    assert!(
        first["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("Public channels: general")
    );
    let repair = requests[1].1["messages"][3]["content"].as_str().unwrap();
    assert!(repair.contains("greeting"), "{repair}");
}

#[tokio::test]
async fn ai_speaks_anthropics_api() {
    let server = start().await;
    let admin = admin(&server).await;
    // Anthropic's API gets its own headers and request shape.
    let (anthropic, seen) = fake_ai(vec!["```lua\nprint(\"hi\")\n```"]).await;
    admin
        .post(
            "/settings/ai",
            &[
                ("protocol", "anthropic"),
                ("base_url", &anthropic),
                ("model", "claude-opus-5"),
                ("api_key", "sk-ant-test"),
            ],
        )
        .await;
    let draft = json_ok(&admin, "/automations/ai", &json!({ "prompt": "say hi" })).await;
    assert_eq!(draft["source"], "print(\"hi\")\n");
    let (headers, body) = seen.lock().unwrap()[0].clone();
    assert_eq!(headers["x-api-key"], "sk-ant-test");
    assert_eq!(headers["anthropic-version"], "2023-06-01");
    assert_eq!(headers["anthropic-beta"], "server-side-fallback-2026-07-01");
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["max_tokens"], 16_000);
    assert!(body["system"].as_str().unwrap().contains("Sideporch"));

    // Saving without a key keeps the stored one; disconnecting removes it.
    admin
        .post(
            "/settings/ai",
            &[
                ("protocol", "anthropic"),
                ("model", "claude-sonnet-5"),
                ("api_key", ""),
            ],
        )
        .await;
    assert!(admin.page("/settings/ai").await.contains("ending in …test"));
    admin.post("/settings/ai/remove", &[]).await;
    assert!(
        admin
            .page("/automations/new")
            .await
            .contains("No AI provider is connected yet")
    );
}

const GREETINGS: &str = "local greetings = {}\n\nfunction greetings.hello(name)\n  return \"Hello, \" .. name\nend\n\nreturn greetings\n";
const WEATHER: &str = "local greetings = require(\"greetings\")\n\nsideporch.command(\"hi\", function(cmd)\n  local key = sideporch.secret(\"WEATHER_KEY\")\n  sideporch.respond(cmd, greetings.hello(cmd.user.name) .. (key and \"\" or \"!\"))\nend)\n";

/// Starts an import: the preview of `bundle`.
async fn preview_import(admin: &Browser, bundle: &str) -> reqwest::Response {
    admin
        .client
        .post(admin.url("/automations/import"))
        .header("cookie", &admin.cookie)
        .multipart(reqwest::multipart::Form::new().text("bundle", bundle.to_owned()))
        .send()
        .await
        .unwrap()
}

/// The list entry of the automation called `name`.
fn listed<'a>(list: &'a str, name: &str) -> &'a str {
    between(list, &format!(">{name}<"), "</li>")
}

#[tokio::test]
async fn automations_travel_between_servers_as_bundles() {
    let server = start().await;
    let admin = admin(&server).await;
    let library = admin
        .post(
            "/automations",
            &[
                ("name", "greetings"),
                ("source", GREETINGS),
                ("kind", "library"),
            ],
        )
        .await;
    assert_eq!(library.status(), StatusCode::SEE_OTHER);
    let weather = save(&admin, "Weather", WEATHER).await;
    save(
        &admin,
        "Welcome",
        "sideporch.on(\"member_joined\", function(event)\n  sideporch.post(\"general\", \"Welcome!\")\nend)\n",
    )
    .await;

    // One automation brings the library it needs, and names its secrets
    // but never their values, its webhook or its data.
    let id = weather.trim_start_matches("/automations/");
    let response = admin.get(&format!("/automations/export?id={id}")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"weather.sideporch.json\"")
    );
    let text = response.text().await.unwrap();
    assert!(!text.contains("/hooks/"));
    let bundle: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(bundle["format"], "sideporch-automations");
    assert_eq!(bundle["version"], 1);
    let items = bundle["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["kind"], "library");
    assert_eq!(items[0]["name"], "greetings");
    assert_eq!(items[1]["name"], "Weather");
    assert_eq!(items[1]["secrets"], json!(["WEATHER_KEY"]));
    assert_eq!(items[1]["requires"], json!(["greetings"]));
    let all: Value = admin.get("/automations/export").await.json().await.unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 3);

    // Another server previews the bundle before importing anything.
    let other = start().await;
    let theirs = common::admin(&other).await;
    let old = save(&theirs, "Weather", "print(\"the old one\")\n").await;
    let preview = preview_import(&theirs, &text).await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = preview.text().await.unwrap();
    assert!(preview.contains("WEATHER_KEY"), "{preview}");
    assert!(between(&preview, ">greetings<", "</li>").contains("New"));
    assert!(between(&preview, ">Weather<", "</li>").contains("already has"));
    assert!(!theirs.page("/automations").await.contains("greetings"));

    // Imported as a copy, switched off until someone reviews it.
    let done = theirs
        .post(
            "/automations/import/confirm",
            &[
                ("bundle", &text),
                ("action_0", "import"),
                ("action_1", "copy"),
            ],
        )
        .await;
    assert_eq!(done.status(), StatusCode::SEE_OTHER);
    let list = theirs.page(&location(&done)).await;
    assert!(list.contains("Imported 2"), "{list}");
    assert!(listed(&list, "Weather (imported)").contains(">Off<"));
    assert!(listed(&list, "Weather").contains(">On<"));
    assert!(unescape(&list).contains("require(\"greetings\")"));

    // Replacing takes over the existing one, and switches it off too.
    theirs
        .post(
            "/automations/import/confirm",
            &[
                ("bundle", &text),
                ("action_0", "skip"),
                ("action_1", "replace"),
            ],
        )
        .await;
    let list = theirs.page("/automations").await;
    assert!(listed(&list, "Weather").contains(">Off<"));
    let editor = theirs.page(&old).await;
    assert!(unescape(&editor).contains("WEATHER_KEY"));

    // Anything else is refused with a reason.
    for (bundle, reason) in [
        ("not json", "isn't a Sideporch automation file"),
        (
            r#"{"format":"something-else","version":1,"items":[]}"#,
            "isn't a Sideporch automation file",
        ),
        (
            r#"{"format":"sideporch-automations","version":3,"items":[]}"#,
            "newer Sideporch",
        ),
    ] {
        let refused = preview_import(&theirs, bundle).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(refused.text().await.unwrap().contains(reason), "{bundle}");
    }
}

#[tokio::test]
async fn agents_export_and_import_automations_over_mcp() {
    let server = start().await;
    let admin = admin(&server).await;
    admin
        .post(
            "/automations",
            &[
                ("name", "greetings"),
                ("source", GREETINGS),
                ("kind", "library"),
            ],
        )
        .await;
    let weather = save(&admin, "Weather", WEATHER).await;
    let weather: i64 = weather.trim_start_matches("/automations/").parse().unwrap();
    let token = mcp_token(&admin).await;

    // The same file Export downloads, with the library the automation needs.
    let exported = call(
        &server.base,
        &token,
        "export_automations",
        json!({ "ids": [weather] }),
    )
    .await;
    let bundle = exported["structuredContent"].clone();
    assert_eq!(bundle["format"], "sideporch-automations", "{exported}");
    let names: Vec<&str> = bundle["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["greetings", "Weather"]);

    // Another server previews it.
    let other = start().await;
    let theirs = common::admin(&other).await;
    save(&theirs, "Weather", "print(\"the old one\")\n").await;
    let their_token = mcp_token(&theirs).await;
    let preview = call(
        &other.base,
        &their_token,
        "preview_import",
        json!({ "bundle": bundle }),
    )
    .await;
    let items = preview["structuredContent"]["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(items[0]["status"], "new", "{preview}");
    assert_eq!(items[0]["suggested"], "import");
    assert_eq!(items[1]["status"], "name_taken");
    assert_eq!(items[1]["suggested"], "copy");
    assert_eq!(items[1]["missing_secrets"], json!(["WEATHER_KEY"]));

    // A choice that doesn't fit is refused before anything is imported.
    let refused = call(
        &other.base,
        &their_token,
        "import_automations",
        json!({ "bundle": bundle, "actions": ["replace", "copy"] }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");

    // Importing takes the suggestions unless told otherwise, switched off.
    let imported = call(
        &other.base,
        &their_token,
        "import_automations",
        json!({ "bundle": serde_json::to_string(&bundle).unwrap(), "actions": [null, "replace"] }),
    )
    .await;
    let imported = imported["structuredContent"]["imported"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(imported.len(), 2, "{imported:?}");
    assert_eq!(imported[0]["action"], "import");
    assert_eq!(imported[1]["action"], "replace");
    let replaced = imported[1]["id"].as_i64().unwrap();
    let got = call(
        &other.base,
        &their_token,
        "get_automation",
        json!({ "id": replaced }),
    )
    .await;
    assert_eq!(got["structuredContent"]["enabled"], false);
    let versions = call(
        &other.base,
        &their_token,
        "list_versions",
        json!({ "id": replaced }),
    )
    .await;
    assert!(
        versions.to_string().contains("MCP: Test agent"),
        "{versions}"
    );
}

const MORROW: &str = r#"/// Counts the kudos people give.
import sideporch

import praise

pub fn on_message(message: sideporch.Message) {
    if message.text.starts_with("!kudos") {
        let count = sideporch.get("count").and_then(|text| text.parse_int()).unwrap_or(0) + 1
        sideporch.set("count", count.to_string())
        sideporch.reply(message, praise.line(message.author, count))
    }
}

pub pure fn commands() -> List<sideporch.Command> {
    [sideporch.Command(name: "kudos", description: "How many so far")]
}

pub fn on_command(call: sideporch.CommandCall) {
    sideporch.respond(sideporch.get("count").unwrap_or("none"))
}

pub fn on_webhook(request: sideporch.Request) -> sideporch.Response {
    sideporch.post("general", "From outside: " + request.body)
    sideporch.Response(status: 201, body: "thanks")
}
"#;
const PRAISE: &str = "/// What to say about kudos.\npub fn line(from: String, count: Int) -> String {\n    f\"{from} gave kudos number {count}\"\n}\n\ntest \"counts\" {\n    assert_eq(line(\"Ada\", 2), \"Ada gave kudos number 2\")\n}\n";

async fn save_morrow(admin: &Browser, kind: &str, name: &str, source: &str) -> String {
    let response = admin
        .post(
            "/automations",
            &[
                ("name", name),
                ("source", source),
                ("kind", kind),
                ("language", "morrow"),
                ("enabled", "on"),
            ],
        )
        .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    location(&response)
}

#[tokio::test]
async fn morrow_automations_run_beside_lua_ones() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    // The new page offers both languages and starts with Lua.
    let new = admin.page("/automations/new").await;
    assert!(new.contains("data-language=\"lua\"") && new.contains("language=morrow"));
    let new = admin.page("/automations/new?language=morrow").await;
    assert!(new.contains("data-language=\"morrow\"") && new.contains("import sideporch"));

    save_morrow(&admin, "library", "praise", PRAISE).await;
    let path = save_morrow(&admin, "automation", "Kudos", MORROW).await;
    save(
        &admin,
        "Echo",
        "sideporch.on_message(function(msg) if msg.text == '!kudos' then sideporch.reply(msg, 'Lua heard it too') end end)",
    )
    .await;

    admin.send(general, "!kudos", None).await;
    let sent = common::last_message_id(&admin.page(&format!("/c/{general}")).await);
    let thread = format!("/c/{general}/t/{sent}");
    admin.wait_for(&thread, "gave kudos number 1").await;
    admin.wait_for(&thread, "Lua heard it too").await;

    // The page says what the script listens to and what it may do.
    let editor = admin.page(&path).await;
    assert!(editor.contains("data-language=\"morrow\""));
    assert!(editor.contains("post messages") && editor.contains("keep data"));
    let url = between(&editor, "curl -X POST ", " ").to_owned();
    let answer = reqwest::Client::new()
        .post(url)
        .body("hello porch")
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::CREATED);
    assert_eq!(answer.text().await.unwrap(), "thanks");
    admin
        .wait_for(&format!("/c/{general}"), "From outside: hello porch")
        .await;

    // Saving again keeps the language, whatever the form says.
    let id = path.trim_start_matches("/automations/");
    admin
        .post(
            &format!("/automations/{id}"),
            &[
                ("name", "Kudos"),
                ("source", MORROW),
                ("language", "lua"),
                ("enabled", "on"),
            ],
        )
        .await;
    assert!(admin.page(&path).await.contains("data-language=\"morrow\""));
}

#[tokio::test]
async fn the_editor_checks_morrow_scripts() {
    let server = start().await;
    let admin = admin(&server).await;
    save_morrow(&admin, "library", "praise", PRAISE).await;

    let source =
        "import sideporch\npub fn on_message(m: sideporch.Message) {\n    sideporch.log(m.txet)\n}";
    let lint = json_ok(
        &admin,
        "/automations/lint",
        &json!({ "source": source, "language": "morrow" }),
    )
    .await;
    let found = &lint["diagnostics"][0];
    assert_eq!(
        (&found["line"], &found["severity"]),
        (&json!(3), &json!("error"))
    );
    assert_eq!(found["fix"]["edits"][0]["text"], "text", "{lint}");
    let clean = json_ok(
        &admin,
        "/automations/lint",
        &json!({ "source": MORROW, "language": "morrow" }),
    )
    .await;
    assert_eq!(clean["diagnostics"], json!([]), "{clean}");

    let formatted = json_ok(
        &admin,
        "/automations/format",
        &json!({ "source": "pub fn a( )->Int{1}", "language": "morrow" }),
    )
    .await;
    assert_eq!(
        formatted["source"], "pub fn a() -> Int { 1 }\n",
        "{formatted}"
    );

    let report = json_ok(
        &admin,
        "/automations/test",
        &json!({
            "source": MORROW,
            "language": "morrow",
            "trigger": { "kind": "message", "text": "!kudos", "channel": "general" }
        }),
    )
    .await;
    assert_eq!(report["ok"], true, "{report}");
    assert!(
        report["log"][0]
            .as_str()
            .unwrap()
            .contains("gave kudos number 1")
    );
    assert_eq!(
        report["triggers"]["permissions"],
        json!(["post", "store"]),
        "{report}"
    );

    // A failing test of the script's own fails the run.
    let failing = PRAISE.replace("number 2\"", "number 3\"");
    let report = json_ok(
        &admin,
        "/automations/test",
        &json!({ "source": failing, "language": "morrow", "trigger": { "kind": "load" } }),
    )
    .await;
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["tests"][0]["passed"], false);
}

#[tokio::test]
async fn morrow_automations_travel_with_their_language() {
    let server = start().await;
    let admin = admin(&server).await;
    save_morrow(&admin, "library", "praise", PRAISE).await;
    let path = save_morrow(&admin, "automation", "Kudos", MORROW).await;
    let id = path.trim_start_matches("/automations/");
    let text = admin
        .get(&format!("/automations/export?id={id}"))
        .await
        .text()
        .await
        .unwrap();
    let bundle: Value = serde_json::from_str(&text).unwrap();
    // Older servers would run the scripts as Lua, so they must refuse.
    assert_eq!(bundle["version"], 2);
    assert_eq!(bundle["items"][0]["language"], "morrow");
    assert_eq!(bundle["items"][1]["requires"], json!(["praise"]));

    let other = start().await;
    let theirs = common::admin(&other).await;
    save(&theirs, "Kudos", "print(\"a Lua one\")").await;
    let preview = preview_import(&theirs, &text).await.text().await.unwrap();
    let kudos = between(&preview, ">Kudos<", "</li>");
    assert!(kudos.contains("post messages"), "{kudos}");
    // A Lua automation of the same name can't become a Morrow one.
    assert!(!kudos.contains("value=\"replace\""), "{kudos}");
    let done = theirs
        .post(
            "/automations/import/confirm",
            &[
                ("bundle", &text),
                ("action_0", "import"),
                ("action_1", "copy"),
            ],
        )
        .await;
    let list = theirs.page(&location(&done)).await;
    assert!(list.contains("Imported 2"), "{list}");
    assert!(listed(&list, "Kudos (imported)").contains("Morrow"));
}

#[tokio::test]
async fn agents_write_morrow_over_mcp() {
    let server = start().await;
    let admin = admin(&server).await;
    let base = &server.base;
    let token = mcp_token(&admin).await;
    let reference = call(
        base,
        &token,
        "get_api_reference",
        json!({ "language": "morrow" }),
    )
    .await;
    let reference = reference["content"][0]["text"].as_str().unwrap();
    assert!(reference.contains("pub record Message") && reference.contains("on_message"));

    let refused = call(
        base,
        &token,
        "save_automation",
        json!({ "name": "Broken", "language": "morrow", "source": "pub fn a() -> Int { \"\" }" }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let saved = call(
        base,
        &token,
        "save_automation",
        json!({ "name": "praise", "kind": "library", "language": "morrow", "source": PRAISE }),
    )
    .await;
    let id = saved["structuredContent"]["id"].as_i64().unwrap();
    assert_eq!(saved["structuredContent"]["language"], "morrow", "{saved}");
    // Leaving the language out keeps it; naming another is refused.
    let kept = call(
        base,
        &token,
        "save_automation",
        json!({ "id": id, "name": "praise", "kind": "library", "source": PRAISE }),
    )
    .await;
    assert_eq!(kept["structuredContent"]["language"], "morrow", "{kept}");
    let refused = call(
        base,
        &token,
        "save_automation",
        json!({ "id": id, "name": "praise", "language": "lua", "source": "return {}" }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    // The tools' names from before Morrow still work.
    let lint = call(base, &token, "lint_lua", json!({ "source": "x = " })).await;
    assert!(
        lint["structuredContent"]["diagnostics"][0].is_object(),
        "{lint}"
    );
}

#[tokio::test]
async fn ai_writes_morrow_when_asked() {
    let server = start().await;
    let admin = admin(&server).await;
    let (ai, seen) = fake_ai(vec![
        "```morrow\nimport sideporch\npub fn on_message(m: sideporch.Message) { sideporch.log(m.txet) }\n```",
        "Fixed.\n```morrow\nimport sideporch\n\npub fn on_message(m: sideporch.Message) {\n    sideporch.log(m.text)\n}\n```\nIt logs.",
    ])
    .await;
    admin
        .post(
            "/settings/ai",
            &[
                ("protocol", "openai"),
                ("base_url", &format!("{ai}/v1")),
                ("model", "local-coder"),
                ("api_key", "sk-test-1234"),
            ],
        )
        .await;
    let answer = json_ok(
        &admin,
        "/automations/ai",
        &json!({ "prompt": "log messages", "language": "morrow" }),
    )
    .await;
    assert!(
        answer["source"].as_str().unwrap().contains("m.text"),
        "{answer}"
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].1.to_string().contains("pub record Message"));
    assert!(seen[1].1.to_string().contains("txet"));
}
