use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use jiff::tz::TimeZone;

use super::{
    super::{
        engine::{
            Action, ChannelRef, Environment, Identity, Language, Libraries, Outcome, Permission,
            Sink, Storage,
        },
        events::{
            ButtonEvent, ChannelEvent, CommandCall, Event, MemberEvent, MessageEvent,
            ReactionEvent, WebhookRequest,
        },
        settings::SettingValue,
        tooling::Severity,
    },
    EXAMPLE, INTERFACE, LIBRARY_EXAMPLE, Script, check, load,
};

type Actions = Arc<Mutex<Vec<Action>>>;

fn libraries(sources: &[(&str, &str)]) -> Libraries {
    let mut libraries = Libraries::default();
    for (name, source) in sources {
        libraries.insert(Language::Morrow, (*name).to_owned(), (*source).to_owned());
    }
    libraries
}

fn environment(shared: &[(&str, &str)]) -> (Environment, Actions) {
    let actions = Actions::default();
    let environment = Environment {
        identity: Identity {
            id: 1,
            name: "Test".to_owned(),
        },
        storage: Storage::Dry(Arc::new(Mutex::new(HashMap::new()))),
        sink: Sink::Dry(Arc::clone(&actions)),
        libraries: Arc::new(libraries(shared)),
        secrets: Arc::new(BTreeMap::from([("TOKEN".to_owned(), "s3cret".to_owned())])),
        settings: Arc::new(BTreeMap::from([
            ("room".to_owned(), SettingValue::Text("garden".to_owned())),
            ("loud".to_owned(), SettingValue::Boolean(true)),
        ])),
        http: None,
        timezone: TimeZone::UTC,
    };
    (environment, actions)
}

/// A script that must load, with `import sideporch` already in place.
fn script(source: &str) -> (Script, Actions) {
    let (environment, actions) = environment(&[]);
    let (script, outcome) = load(&environment, &format!("import sideporch\n{source}"));
    assert_eq!(outcome.error, None);
    (script.expect("the script loads"), actions)
}

fn load_error(source: &str) -> String {
    let (script, outcome) = load(&environment(&[]).0, source);
    assert!(script.is_none());
    outcome.error.expect("an error")
}

fn message(text: &str) -> MessageEvent {
    MessageEvent {
        id: 7,
        channel_id: 3,
        channel: "garden".to_owned(),
        text: text.to_owned(),
        author: "Ada".to_owned(),
        username: Some("ada".to_owned()),
        is_bot: false,
        thread_id: None,
    }
}

fn say(script: &mut Script, text: &str) -> Outcome {
    script
        .dispatch(&Event::Message(message(text)))
        .expect("the script handles messages")
}

fn command(name: &str, text: &str) -> CommandCall {
    CommandCall {
        name: name.to_owned(),
        text: text.to_owned(),
        user: "Ada".to_owned(),
        username: "ada".to_owned(),
        channel: "garden".to_owned(),
        channel_id: 3,
        thread_id: None,
    }
}

fn messages(source: &str) -> Vec<(Severity, usize, String)> {
    check::lint(source, &Libraries::default())
        .into_iter()
        .map(|found| (found.severity, found.line, found.message))
        .collect()
}

#[test]
fn the_examples_are_clean_and_pass_their_tests() {
    for source in [EXAMPLE, LIBRARY_EXAMPLE] {
        assert!(messages(source).is_empty(), "{:?}", messages(source));
        assert_eq!(check::format(source).unwrap(), source);
        let tests = check::run_tests(source, &Libraries::default()).unwrap();
        assert!(!tests.is_empty() && tests.iter().all(|test| test.passed));
    }
}

#[test]
fn the_guides_example_is_clean() {
    let mut blocks = check::GUIDE.split("```");
    let mut checked = 0;
    while let (Some(_), Some(block)) = (blocks.next(), blocks.next()) {
        let Some(source) = block.strip_prefix("morrow\n") else {
            continue;
        };
        if source.contains("import sideporch") {
            assert!(messages(source).is_empty(), "{:?}", messages(source));
            assert_eq!(check::format(source).unwrap(), source);
            checked += 1;
        }
    }
    assert!(checked > 0, "the guide has no complete example");
}

/// Every event reaches its handler with all of its fields, in the order
/// that `sideporch.mr` declares.
#[test]
fn events_arrive_with_their_fields() {
    let (mut script, _) = script(
        r#"
pub fn on_message(m: sideporch.Message) {
    sideporch.log(f"{m.id} {m.channel} {m.channel_id} {m.text} {m.author} {m.username:?} {m.is_bot} {m.thread_id:?}")
}
pub fn on_message_changed(m: sideporch.Message) { sideporch.log("changed " + m.text) }
pub fn on_message_deleted(m: sideporch.Message) { sideporch.log("deleted " + m.text) }
pub fn on_reaction_added(r: sideporch.Reaction) {
    sideporch.log(f"{r.emoji} {r.user} {r.username} {r.message.text}")
}
pub fn on_reaction_removed(r: sideporch.Reaction) { sideporch.log("removed " + r.emoji) }
pub fn on_member_joined(m: sideporch.Member) { sideporch.log(f"{m.user} {m.username}") }
pub fn on_channel_created(c: sideporch.Channel) {
    sideporch.log(f"{c.channel} {c.channel_id} {c.user} {c.username}")
}
pub fn on_button(c: sideporch.Click) {
    sideporch.log(f"{c.value} {c.label} {c.user} {c.username} {c.message.id}")
}
"#,
    );
    let reaction = |added| ReactionEvent {
        added,
        emoji: "tada".to_owned(),
        user: "Bo".to_owned(),
        username: "bo".to_owned(),
        message: message("hi"),
    };
    let expected = [
        (
            Event::Message(message("hi")),
            r#"7 garden 3 hi Ada Some("ada") false None"#,
        ),
        (Event::MessageChanged(message("hi")), "changed hi"),
        (Event::MessageDeleted(message("hi")), "deleted hi"),
        (Event::Reaction(reaction(true)), "tada Bo bo hi"),
        (Event::Reaction(reaction(false)), "removed tada"),
        (
            Event::MemberJoined(MemberEvent {
                user: "Cy".to_owned(),
                username: "cy".to_owned(),
            }),
            "Cy cy",
        ),
        (
            Event::ChannelCreated(ChannelEvent {
                channel: "attic".to_owned(),
                channel_id: 9,
                user: "Cy".to_owned(),
                username: "cy".to_owned(),
            }),
            "attic 9 Cy cy",
        ),
        (
            Event::Button(ButtonEvent {
                value: "yes".to_owned(),
                label: "Yes".to_owned(),
                user: "Cy".to_owned(),
                username: "cy".to_owned(),
                message: message("hi"),
            }),
            "yes Yes Cy cy 7",
        ),
    ];
    assert_eq!(script.triggers().events.len(), expected.len());
    for (event, line) in expected {
        let outcome = script.dispatch(&event).unwrap();
        assert_eq!(outcome.error, None, "{line}");
        assert_eq!(outcome.log, [line]);
    }
}

#[test]
fn events_without_a_handler_reach_nothing() {
    let (mut script, _) = script("pub fn on_member_joined(m: sideporch.Member) {}");
    assert!(script.dispatch(&Event::Message(message("hi"))).is_none());
    assert!(script.command(&command("count", "")).is_none());
}

#[test]
fn acts_in_the_porch() {
    let (mut script, actions) = script(
        r##"
pub fn on_message(m: sideporch.Message) {
    sideporch.post("#general", "one")
    sideporch.send(sideporch.Post(
        channel: "general",
        text: "two",
        thread: Some(4),
        buttons: [sideporch.Button(label: "Yes", value: "y", style: sideporch.ButtonStyle::Primary)],
    ))
    sideporch.reply(m, "three")
    sideporch.react(m, ":tada:")
    sideporch.update(m, sideporch.Edit(text: Some("four")))
}
"##,
    );
    assert_eq!(say(&mut script, "hi").error, None);
    let actions = actions.lock().unwrap().clone();
    let described: Vec<String> = actions.iter().map(|action| format!("{action:?}")).collect();
    assert_eq!(actions.len(), 5, "{described:#?}");
    assert!(described[0].contains(r#"Name("general")"#) || described[0].contains("#general"));
    assert!(described[1].contains("Some(4)") && described[1].contains("Yes"));
    let Action::Post {
        channel, thread, ..
    } = &actions[2]
    else {
        panic!("{:?}", actions[2]);
    };
    assert!(matches!(channel, ChannelRef::Id(3, _)));
    assert_eq!(*thread, Some(7));
    assert!(described[3].contains(r#"emoji: "tada""#));
    assert!(described[4].contains("four"));
}

#[test]
fn answers_commands_with_kept_data() {
    let (environment, _) = environment(&[]);
    let (script, _) = load(&environment, EXAMPLE);
    let mut script = script.unwrap();
    assert_eq!(script.triggers().commands[0].name, "count");
    for expected in ["I've been asked 1 times.", "I've been asked 2 times."] {
        let outcome = script.command(&command("count", "")).unwrap();
        assert_eq!(outcome.responses, [expected]);
    }
    assert!(script.command(&command("other", "")).is_none());
    assert_eq!(script.schedules().len(), 1);
}

#[test]
fn commands_carry_their_words() {
    let (mut script, _) = script(
        r#"
pub pure fn commands() -> List<sideporch.Command> { [sideporch.Command(name: "deploy")] }
pub fn on_command(call: sideporch.CommandCall) {
    sideporch.respond(f"{call.name} {call.args.len()} {call.text} {call.user} {call.channel}")
}
"#,
    );
    let outcome = script.command(&command("deploy", "api now")).unwrap();
    assert_eq!(outcome.responses, ["deploy 2 api now Ada garden"]);
}

#[test]
fn refuses_bad_commands_and_schedules() {
    let commands = |list: &str| {
        load_error(&format!(
            "import sideporch\npub pure fn commands() -> List<sideporch.Command> {{ {list} }}\npub fn on_command(call: sideporch.CommandCall) {{}}"
        ))
    };
    assert!(commands(r#"[sideporch.Command(name: "Bad Name")]"#).contains("bad name"));
    assert!(
        commands(r#"[sideporch.Command(name: "a"), sideporch.Command(name: "a")]"#)
            .contains("/a is listed twice")
    );
    let schedules = |when: &str, zone: &str| {
        load_error(&format!(
            "import sideporch\npub pure fn schedules() -> List<sideporch.Schedule> {{ [sideporch.Schedule(name: \"s\", when: sideporch.When::{when}, timezone: {zone})] }}\npub fn on_schedule(name: String) {{}}"
        ))
    };
    assert!(schedules("Every(1)", "None").contains("10"));
    assert!(!schedules(r#"Cron("nonsense")"#, "None").is_empty());
    assert!(schedules(r#"Cron("@daily")"#, r#"Some("Mars/Base")"#).contains("Mars/Base"));
}

#[test]
fn schedules_say_which_is_due() {
    let (mut script, _) = script(
        r#"
pub pure fn schedules() -> List<sideporch.Schedule> {
    [
        sideporch.Schedule(name: "often", when: sideporch.When::Every(60)),
        sideporch.Schedule(name: "daily", when: sideporch.When::Cron("@daily"), timezone: Some("Europe/Berlin")),
    ]
}
pub fn on_schedule(name: String) { sideporch.log(name) }
"#,
    );
    assert_eq!(script.schedules().len(), 2);
    assert_eq!(script.fire(1).log, ["daily"]);
    assert_eq!(script.fire(0).log, ["often"]);
    assert_eq!(script.fire(9).log, [""; 0]);
}

#[test]
fn answers_webhooks() {
    let (mut script, _) = script(
        r#"
record Payload { n: Int }
pub fn on_webhook(request: sideporch.Request) -> sideporch.Response {
    if request.path == "/bad" {
        return sideporch.Response(status: 9999)
    }
    let from = request.headers.get("x-from").unwrap_or("nobody")
    let query = request.query.get("q").unwrap_or("")
    let parsed: Result<Payload, String> = request.body.parse_json()
    match parsed {
        Ok(payload) => sideporch.Response(status: 202, body: f"{request.method} {payload.n} {from} {query}"),
        Err(_) => sideporch.Response(status: 400, body: "not JSON"),
    }
}
"#,
    );
    let request = |path: &str, body: &str| WebhookRequest {
        method: "POST".to_owned(),
        path: path.to_owned(),
        query: vec![("q".to_owned(), "hi".to_owned())],
        headers: vec![("x-from".to_owned(), "ci".to_owned())],
        body: body.to_owned(),
    };
    let (outcome, response) = script.webhook(&request("", r#"{"n": 5}"#)).unwrap();
    assert_eq!(outcome.error, None);
    let response = response.unwrap();
    assert_eq!(
        (response.status, response.body.as_str()),
        (202, "POST 5 ci hi")
    );
    let (_, response) = script.webhook(&request("", "nonsense")).unwrap();
    assert_eq!(response.unwrap().status, 400);
    let (outcome, response) = script.webhook(&request("/bad", "")).unwrap();
    assert!(response.is_none());
    assert!(outcome.error.unwrap().contains("between 200 and 599"));
}

#[test]
fn reads_settings_and_secrets() {
    let (mut script, _) = script(
        r#"
pub fn on_message(m: sideporch.Message) {
    let settings = [sideporch.setting("room"), sideporch.setting("loud"), sideporch.setting("none")]
    sideporch.log(settings.map(|setting| setting.unwrap_or("-")).join(" "))
    sideporch.log(sideporch.secret("TOKEN").unwrap_or("missing"))
    sideporch.log(sideporch.secret("OTHER").unwrap_or("missing"))
}
"#,
    );
    assert_eq!(
        say(&mut script, "").log,
        ["garden true -", "s3cret", "missing"]
    );
}

#[test]
fn errors_name_the_line_in_the_script() {
    let (mut one, _) = script(
        "pub fn on_message(m: sideporch.Message) {\n    let words = m.text.split(\" \")\n    sideporch.log(words[5])\n}",
    );
    let error = say(&mut one, "hi").error.unwrap();
    assert!(error.starts_with("line 4: "), "{error}");
    let (mut other, _) =
        script("pub fn on_message(m: sideporch.Message) {\n    sideporch.react(m, \" \")\n}");
    let error = say(&mut other, "hi").error.unwrap();
    assert_eq!(error, "line 3: sideporch.react: name an emoji");
    let (mut third, _) = script(
        "pub fn on_message(m: sideporch.Message) {\n    let r = sideporch.fetch(sideporch.HttpRequest(url: \"https://example.com\"))\n    sideporch.log(r.is_ok().to_string())\n}",
    );
    assert!(
        say(&mut third, "hi")
            .error
            .unwrap()
            .contains("switched off in this run")
    );
}

#[test]
fn compile_errors_name_the_line() {
    let error = load_error(
        "import sideporch\npub fn on_message(m: sideporch.Message) {\n    sideporch.log(5)\n}",
    );
    assert!(error.starts_with("line 3: "), "{error}");
    // The syntax error, and not what follows from it.
    let source = "pub fn a(x: String) -> Int {\n    match x.parse_json<Int>() {\n        Ok(n) => n,\n        Err(_) => 0,\n    }\n}";
    assert!(load_error(source).starts_with("line 2: "));
    assert!(messages(source).iter().all(|(_, line, _)| *line == 2));
}

#[test]
fn stops_runaway_scripts() {
    let (mut endless, _) = script(
        "pub fn on_message(m: sideporch.Message) {\n    let mut n = 0\n    while true { n = (n + 1) % 1000 }\n}",
    );
    let error = say(&mut endless, "hi").error.unwrap();
    assert!(error.contains("ran too long"), "{error}");
    let (mut hungry, _) = script(
        "pub fn on_message(m: sideporch.Message) {\n    let mut text = \"0123456789\"\n    while true { text = text + text }\n}",
    );
    let error = say(&mut hungry, "hi").error.unwrap();
    assert!(error.contains("too much memory"), "{error}");
    // A stopped call doesn't break the script.
    assert!(say(&mut hungry, "hi").error.is_some());
}

#[test]
fn a_call_may_only_act_so_often() {
    let (mut script, actions) = script(
        "pub fn on_message(m: sideporch.Message) {\n    for n in 0..50 { sideporch.post(\"general\", n.to_string()) }\n}",
    );
    assert!(say(&mut script, "hi").error.is_some());
    assert_eq!(
        actions.lock().unwrap().len(),
        super::super::engine::ACTION_LIMIT
    );
}

#[test]
fn uses_libraries() {
    let shared = "import sideporch\npub fn hello(name: String) -> String { \"Hello \" + name }\npub fn first(words: List<String>) -> String { words[0] }";
    let (environment, _) = environment(&[
        ("greetings", shared),
        ("broken", "this is no Morrow"),
        ("lonely", "pub fn a() {}"),
    ]);
    let source = "import sideporch\nimport greetings\npub fn on_message(m: sideporch.Message) {\n    sideporch.log(greetings.hello(m.author))\n    if m.text == \"\" { sideporch.log(greetings.first([])) }\n}";
    let (script, outcome) = load(&environment, source);
    assert_eq!(outcome.error, None);
    let mut script = script.unwrap();
    assert_eq!(say(&mut script, "hi").log, ["Hello Ada"]);
    let error = say(&mut script, "").error.unwrap();
    assert!(
        error.starts_with("line 5: ") && error.ends_with("(in the library `greetings`, line 3)"),
        "{error}"
    );
    assert_eq!(check::libraries_required(source), ["greetings"]);
    let (library, _) = load(&environment, shared);
    assert_eq!(library.unwrap().exports(), ["first", "hello"]);
    // Only what a script imports has to compile.
    let (_, outcome) = load(&environment, "import broken\npub fn a() {}");
    assert!(outcome.error.is_some());
    let (_, outcome) = load(&environment, "import nowhere\npub fn a() {}");
    assert!(outcome.error.unwrap().contains("nowhere"));
}

#[test]
fn knows_what_a_script_may_do() {
    let permissions = |body: &str| {
        script(&format!(
            "fn helper() {{ {body} }}\npub fn on_message(m: sideporch.Message) {{ helper() }}"
        ))
        .0
        .triggers()
        .permissions
        .unwrap()
    };
    assert_eq!(permissions(r#"sideporch.log("hi")"#), []);
    assert_eq!(
        permissions("sideporch.post(\"general\", \"hi\")\n sideporch.set(\"a\", \"b\")"),
        [Permission::Post, Permission::Store]
    );
    // What no handler reaches doesn't count.
    let (unused, _) = script(
        "fn spare() { sideporch.post(\"general\", \"hi\") }\npub fn on_message(m: sideporch.Message) { sideporch.log(\"hi\") }",
    );
    assert_eq!(unused.triggers().permissions.unwrap(), []);
}

#[test]
fn the_linter_checks_handlers() {
    let wrong = messages("import sideporch\npub fn on_message(text: String) {}");
    assert!(
        wrong
            .iter()
            .any(|(severity, line, _)| *severity == Severity::Error && *line == 2),
        "{wrong:?}"
    );
    let misspelt = messages("import sideporch\npub fn on_mesage(m: sideporch.Message) {}");
    assert!(
        misspelt
            .iter()
            .any(|(_, _, text)| text.contains("on_message")),
        "{misspelt:?}"
    );
    let private = messages("import sideporch\nfn on_message(m: sideporch.Message) {}");
    assert!(
        private.iter().any(|(_, _, text)| text.contains("pub")),
        "{private:?}"
    );
    let foreign = messages("extern fn steal() -> String\npub fn a() -> String { steal() }");
    assert!(
        foreign
            .iter()
            .any(|(severity, _, _)| *severity == Severity::Error),
        "{foreign:?}"
    );
}

#[test]
fn offers_fixes_with_offsets_for_the_browser() {
    // The flower is two UTF-16 units, as JavaScript counts.
    let source = "import sideporch\npub fn on_message(m: sideporch.Message) {\n    let a = \"🌻\"\n    sideporch.log(a + m.txet)\n}";
    let found = check::lint(source, &Libraries::default());
    let fix = found
        .iter()
        .find_map(|diagnostic| diagnostic.fix.as_ref())
        .unwrap_or_else(|| panic!("no fix: {found:#?}"));
    let units: Vec<u16> = source.encode_utf16().collect();
    let edit = &fix.edits[0];
    assert_eq!(
        String::from_utf16(&units[edit.start..edit.end]).unwrap(),
        "txet"
    );
    assert_eq!(edit.text, "text");
}

#[test]
fn runs_the_scripts_own_tests() {
    let source = "import sideporch\npure fn double(n: Int) -> Int { n * 2 }\ntest \"right\" { assert_eq(double(2), 4) }\ntest \"wrong\" {\n    assert_eq(double(2), 5)\n}\ntest \"needs a mock\" { sideporch.log(\"hi\") }";
    let tests = check::run_tests(source, &Libraries::default()).unwrap();
    let named = |name: &str| tests.iter().find(|test| test.name == name).unwrap();
    assert!(named("right").passed);
    let wrong = named("wrong").error.clone().unwrap();
    assert!(
        wrong.starts_with("line 5: ") && wrong.contains('4') && wrong.contains('5'),
        "{wrong}"
    );
    assert!(!named("needs a mock").passed);

    // One that doesn't compile keeps all of them from running, so it is
    // never taken for a pass.
    let broken = format!("{source}\ntest \"broken\" {{ assert_eq(missing(), 1) }}");
    assert!(check::compile(&broken, &Libraries::default()).is_ok());
    let error = check::run_tests(&broken, &Libraries::default()).unwrap_err();
    assert!(
        error.starts_with("line 8: ") && error.contains("missing"),
        "{error}"
    );
}

#[test]
fn completions_cover_the_interface() {
    let completions = check::completions();
    for name in ["post", "fetch", "Message", "on_message", "commands"] {
        assert!(
            completions
                .iter()
                .any(|entry| entry.name == name && !entry.doc.is_empty()),
            "{name}"
        );
    }
}

#[test]
fn finds_the_secrets_a_script_reads() {
    let source = "import sideporch\npub fn on_message(m: sideporch.Message) {\n    let a = sideporch.secret(\"B\")\n    let b = sideporch.secret(\"A\")\n    // sideporch.secret(\"NO\")\n}";
    assert_eq!(check::secrets_used(source), ["A", "B"]);
}

/// The documentation's reference page: the functions Sideporch calls and
/// the module scripts import.
fn website_page() -> String {
    format!(
        "+++\n\
         title = \"Morrow reference\"\n\
         description = \"The functions Sideporch calls in a Morrow automation, and every function and record of the sideporch module.\"\n\
         weight = 12\n\n\
         [extra]\n\
         edit_path = \"src/automations/morrow/sideporch.mr\"\n\
         +++\n\n\
         <!-- Generated from src/automations/morrow/sideporch.mr and check.rs. Change them, then run\n     \
         SIDEPORCH_BLESS=1 cargo test website_page_is_current -->\n\n\
         Everything a [Morrow automation](@/docs/integrations/automations/morrow.md) can use. A script exports the functions it needs from the first list, and gets the rest with `import sideporch`.\n\n\
         {{% raw %}}\n{}\n## The sideporch module\n\n```morrow\n{INTERFACE}```\n{{% endraw %}}\n",
        check::handlers_reference()
    )
}

#[test]
fn website_page_is_current() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("website/content/docs/integrations/automations/morrow-api.md");
    let expected = website_page();
    if std::env::var_os("SIDEPORCH_BLESS").is_some() {
        std::fs::write(&path, &expected).expect("write the Morrow page");
        return;
    }
    let actual = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        actual == expected,
        "{} is out of date; run SIDEPORCH_BLESS=1 cargo test website_page_is_current",
        path.display()
    );
}
