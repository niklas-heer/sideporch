# Sideporch automations in Morrow

Morrow is a small language with static types. A script starts with `import sideporch` and exports functions that Sideporch calls by name. The compiler checks every name, type and field before a script runs.

```morrow
/// Answers `/next` with the next open task from another service.
import sideporch

record Task {
    title: String,
    done: Bool = false,
}

fn next_task() -> Result<String, String> {
    let token = sideporch.secret("TASKS_TOKEN").unwrap_or("")
    let request = sideporch.HttpRequest(
        url: "https://tasks.example.com/api/tasks",
        headers: ["Authorization": f"Bearer {token}"],
    )
    let response = sideporch.fetch(request)?
    if !response.ok() {
        return Err(f"status {response.status}")
    }
    let tasks: List<Task> = response.body.parse_json()?
    let Some(task) = tasks.filter(|task| !task.done).get(0) else {
        return Ok("Nothing left to do.")
    }
    Ok(f"Next: {task.title}")
}

pub pure fn commands() -> List<sideporch.Command> {
    [sideporch.Command(name: "next", description: "Show the next task")]
}

pub fn on_command(call: sideporch.CommandCall) {
    match next_task() {
        Ok(text) => sideporch.respond(text),
        Err(problem) => {
            sideporch.log(problem)
            sideporch.respond("The task list didn't answer.")
        },
    }
}

test "skips tasks that are done" {
    mock sideporch.secret = |name| Some("token")
    mock sideporch.fetch = |request| Ok(sideporch.HttpResponse(body: "[{\"title\": \"a\", \"done\": true}, {\"title\": \"b\", \"done\": false}]"))
    assert_eq(next_task(), Ok("Next: b"))
}
```

## The language

- `let x = 1` can't change; `let mut x = 1` can. Values are copied, never shared.
- Types: `Int`, `Float`, `Bool`, `String`, `List<T>` (`[1, 2]`), `Map<K, V>` (`["a": 1]`, empty `[:]`, read with `.get(key)`), `Option<T>`, `Result<T, E>`, records and enums. Numbers never convert by themselves: use `.to_float()`, `.to_int()`, `.to_string()`, `text.parse_int()`.
- The last expression of a block is its value, without a semicolon. `if` and `match` are expressions. `match` must cover every case.
- Text with values: `f"{name} has {count}"`. A string can't stand inside the braces, so put such a value in a `let` first.
- Records are built with named fields, `Task(title: "a")`, and copied with changes, `Task(..task, done: true)`. Fields with a default can be left out. Records and enums from Sideporch need their module: `sideporch.Button(…)`, `sideporch.ButtonStyle::Primary`.
- There is no `null` and there are no exceptions. `Option` holds `Some(x)` or `None`, `Result` holds `Ok(x)` or `Err(e)`. Take them apart with `match`, `let Some(x) = … else { return }`, `.unwrap_or(default)`, `?`, `.map(…)` and `.and_then(…)`.
- `list[0]` stops the script when there is no such item; `list.get(0)` returns an `Option`.
- Lists: `.len()`, `.is_empty()`, `.push(x)` on a `mut` list, `.map`, `.filter`, `.fold(start, |sum, x| …)`, `.any`, `.all`, `.find`, `.contains`, `.sort_by_key`, `.slice(from, to)`, `.join(", ")`. Loops: `for x in list { … }`, `for i in 0..10 { … }`, `while … { … }`.
- Strings: `.chars()` (a list, so `.chars().len()` counts characters), `.trim()`, `.split(" ")`, `.contains`, `.starts_with`, `.ends_with`, `.replace(a, b)`, `.to_lowercase()`, `.to_uppercase()`.
- JSON: `let task: Task = text.parse_json()?` reads the fields the record names, and `task.to_json()` writes them.
- The standard library needs an import, such as `import std.text`, `import std.time`, `import std.regex`, `import std.math`, `import std.url` or `import std.json`.
- Comments start with `//`; `///` above a declaration documents it.

## How scripts work here

- Sideporch finds the functions below by name. They must be `pub`, with exactly these parameters. Leave out the ones you don't need.
- To react only to some events, start with an `if` and return early. Messages by bots and automations never reach a script.
- `commands()` and `schedules()` only return lists; `on_command` and `on_schedule` do the work.
- Variables don't survive a call. Keep data with `sideporch.set` and `sideporch.get`.
- Host functions always need their module: `sideporch.post(…)`.
- A library is a Morrow script whose `pub` functions, records and constants others use after `import its_name`.
- `test "…" { … }` blocks run with every test run in the editor. A test answers the host functions its code calls, as in `mock sideporch.get = |key| Some("4")`, and checks results with `assert(…)` and `assert_eq(…, …)`.
