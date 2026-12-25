//! Compiling, linting, formatting and testing Morrow scripts, and what the
//! editor and agents need to know about Sideporch's side of them.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    sync::{Arc, LazyLock},
};

use morrow::{
    Applicability, CompileLimits, CompileOptions, FuzzOptions, ModuleAnalysis, Program, SourceSet,
    Span, SymbolInfo, SymbolKind, TestCaseResult, TrapKind, analyze, capture_assertion_detail,
    compile_with_options, export_reaches, format_source, run_tests_with,
};
use serde::Serialize;

use super::{INTERFACE, explain, limits};
use crate::automations::{
    engine::{Language, Libraries, Permission},
    tooling::{Diagnostic, Edit, Fix, Positions, Severity},
};

/// The name of the script itself among the modules of a program.
pub const ROOT: &str = "script";
/// Names a Morrow library can't have, because they mean something else.
pub const RESERVED: [&str; 3] = [ROOT, "sideporch", "std"];
/// How to write Morrow scripts for Sideporch.
pub const GUIDE: &str = include_str!("guide.md");
/// Fuel for one test, or for one case of a test with random input.
const TEST_FUEL: u64 = 2_000_000;

/// A function Sideporch calls if a script exports it.
pub struct Handler {
    pub name: &'static str,
    /// The type of its one parameter, and a name for it; `None` if it
    /// takes nothing.
    parameter: Option<(&'static str, &'static str)>,
    /// `Unit` if it returns nothing.
    returns: &'static str,
    /// When Sideporch calls it.
    pub description: &'static str,
}

impl Handler {
    /// The declaration a script should have, without its body.
    pub fn declaration(&self) -> String {
        let parameter = self
            .parameter
            .map_or_else(String::new, |(name, of)| format!("{name}: {of}"));
        let returns = if self.returns == "Unit" {
            String::new()
        } else {
            format!(" -> {}", self.returns)
        };
        let pure = if self.is_list() { "pure " } else { "" };
        format!("pub {pure}fn {}({parameter}){returns}", self.name)
    }

    /// Whether it lists commands or schedules rather than reacting to
    /// something.
    const fn is_list(&self) -> bool {
        self.parameter.is_none()
    }
}

/// Every function Sideporch calls.
pub const HANDLERS: [Handler; 13] = [
    Handler {
        name: "on_message",
        parameter: Some(("message", "sideporch.Message")),
        returns: "Unit",
        description: "Someone posted a message in a public channel or a thread there.",
    },
    Handler {
        name: "on_message_changed",
        parameter: Some(("message", "sideporch.Message")),
        returns: "Unit",
        description: "Someone edited a message. It holds the new text.",
    },
    Handler {
        name: "on_message_deleted",
        parameter: Some(("message", "sideporch.Message")),
        returns: "Unit",
        description: "Someone deleted a message. It holds what the message said.",
    },
    Handler {
        name: "on_reaction_added",
        parameter: Some(("reaction", "sideporch.Reaction")),
        returns: "Unit",
        description: "Someone added a reaction to a message.",
    },
    Handler {
        name: "on_reaction_removed",
        parameter: Some(("reaction", "sideporch.Reaction")),
        returns: "Unit",
        description: "Someone removed a reaction from a message.",
    },
    Handler {
        name: "on_member_joined",
        parameter: Some(("member", "sideporch.Member")),
        returns: "Unit",
        description: "Someone created an account.",
    },
    Handler {
        name: "on_channel_created",
        parameter: Some(("channel", "sideporch.Channel")),
        returns: "Unit",
        description: "Someone created a public channel.",
    },
    Handler {
        name: "on_button",
        parameter: Some(("click", "sideporch.Click")),
        returns: "Unit",
        description: "Someone clicked a button under one of this automation's messages.",
    },
    Handler {
        name: "on_webhook",
        parameter: Some(("request", "sideporch.Request")),
        returns: "sideporch.Response",
        description: "Another service called this automation's webhook URL and waits for the answer.",
    },
    Handler {
        name: "commands",
        parameter: None,
        returns: "List<sideporch.Command>",
        description: "The slash commands this automation answers. Sideporch asks once, when the script loads.",
    },
    Handler {
        name: "on_command",
        parameter: Some(("call", "sideporch.CommandCall")),
        returns: "Unit",
        description: "Someone ran one of the commands that `commands()` lists.",
    },
    Handler {
        name: "schedules",
        parameter: None,
        returns: "List<sideporch.Schedule>",
        description: "When this automation runs by itself. Sideporch asks once, when the script loads.",
    },
    Handler {
        name: "on_schedule",
        parameter: Some(("name", "String")),
        returns: "Unit",
        description: "A schedule that `schedules()` lists is due. `name` says which.",
    },
];

/// The script, `sideporch` and the Morrow libraries. Only what a script
/// imports is compiled, so a broken library elsewhere does no harm.
fn sources(source: &str, libraries: &Libraries) -> Result<SourceSet, String> {
    let mut sources = SourceSet::new();
    sources
        .add(ROOT, source)
        .and_then(|_| sources.add("sideporch", INTERFACE))
        .map_err(|error| error.to_string())?;
    for (name, library) in libraries.in_language(Language::Morrow) {
        if let Err(error) = sources.add(name, library) {
            tracing::warn!(name, %error, "skipped a Morrow library");
        }
    }
    Ok(sources)
}

fn options(include_tests: bool) -> CompileOptions {
    CompileOptions {
        limits: CompileLimits::default(),
        include_tests,
    }
}

/// The program, ready to run, or the first thing that is wrong with it.
pub fn compile(source: &str, libraries: &Libraries) -> Result<Arc<Program>, String> {
    let sources = sources(source, libraries)?;
    match compile_with_options(&sources, ROOT, &options(false)) {
        Ok(program) if problems(&program).is_empty() => Ok(program),
        _ => Err(first_error(source, libraries)),
    }
}

/// The first thing wrong with a script that doesn't compile. Only those
/// need the slower analysis.
fn first_error(source: &str, libraries: &Libraries) -> String {
    lint(source, libraries)
        .into_iter()
        .find(|found| found.severity == Severity::Error)
        .map_or_else(
            || "the script does not compile".to_owned(),
            |found| format!("line {}: {}", found.line, found.message),
        )
}

/// Something the compiler accepts but Sideporch can't work with, and the
/// name it concerns.
struct Problem {
    severity: Severity,
    code: &'static str,
    name: String,
    message: String,
}

/// Checks the handlers and host functions of a program that compiles.
fn problems(program: &Program) -> Vec<Problem> {
    let mut found = Vec::new();
    for handler in &HANDLERS {
        let Some((_, function)) = program.find_export(handler.name) else {
            continue;
        };
        let types = &program.types;
        let parameters: Vec<String> = function
            .sig
            .params
            .iter()
            .map(|parameter| parameter.display_with(types))
            .collect();
        let expected: Vec<&str> = handler.parameter.iter().map(|(_, of)| *of).collect();
        if parameters != expected || function.sig.ret.display_with(types) != handler.returns {
            found.push(Problem {
                severity: Severity::Error,
                code: "handler",
                name: handler.name.to_owned(),
                message: format!(
                    "Sideporch calls `{}` as `{}`",
                    handler.name,
                    handler.declaration()
                ),
            });
        } else if handler.is_list()
            && export_reaches(program, handler.name).is_some_and(|reached| !reached.is_empty())
        {
            found.push(Problem {
                severity: Severity::Error,
                code: "handler",
                name: handler.name.to_owned(),
                message: format!(
                    "`{}` can't call host functions: Sideporch only asks it for a list",
                    handler.name
                ),
            });
        }
    }
    for external in &program.externs {
        if !external.qualified_name.starts_with("sideporch.") {
            found.push(Problem {
                severity: Severity::Error,
                code: "extern",
                name: external.qualified_name.clone(),
                message: format!(
                    "there is no host function `{}`; `import sideporch` has them all",
                    external.qualified_name
                ),
            });
        }
    }
    found
}

/// Points out handlers that would never run, for the functions a script
/// defines.
fn unused_handlers(module: &ModuleAnalysis) -> Vec<Problem> {
    let functions: Vec<&SymbolInfo> = module
        .symbols
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Function && symbol.impl_of.is_none())
        .collect();
    let has = |name: &str| functions.iter().any(|symbol| symbol.name == name);
    let mut found = Vec::new();
    let mut warn = |name: &str, message: String| {
        found.push(Problem {
            severity: Severity::Warning,
            code: "handler",
            name: name.to_owned(),
            message,
        });
    };
    for (list, handler, what) in [
        ("commands", "on_command", "commands"),
        ("schedules", "on_schedule", "schedules"),
    ] {
        if has(handler) && !has(list) {
            warn(
                handler,
                format!("`{handler}` never runs: list this automation's {what} in `{list}()`"),
            );
        } else if has(list) && !has(handler) {
            warn(
                list,
                format!("these {what} do nothing: there is no `{handler}`"),
            );
        }
    }
    for symbol in &functions {
        let known = HANDLERS.iter().any(|handler| handler.name == symbol.name);
        if known && !symbol.public {
            warn(
                &symbol.name,
                format!(
                    "Sideporch only sees `{}` when it is public: write `pub fn`",
                    symbol.name
                ),
            );
        } else if !known
            && symbol.name.starts_with("on_")
            && let Some(meant) = closest(&symbol.name)
        {
            warn(
                &symbol.name,
                format!(
                    "Sideporch never calls `{}`; did you mean `{meant}`?",
                    symbol.name
                ),
            );
        }
    }
    found
}

/// The handler whose name is a typing mistake away from `name`.
fn closest(name: &str) -> Option<&'static str> {
    HANDLERS
        .iter()
        .map(|handler| (distance(name, handler.name), handler.name))
        .filter(|(distance, _)| *distance <= 3)
        .min()
        .map(|(_, name)| name)
}

/// The Levenshtein distance: how many letters to add, drop or change.
fn distance(from: &str, to: &str) -> usize {
    let mut row: Vec<usize> = (0..=to.chars().count()).collect();
    for (index, left) in from.chars().enumerate() {
        let mut diagonal = index;
        let mut before = index.saturating_add(1);
        let mut next = vec![before];
        for (right, above) in to.chars().zip(row.iter().skip(1)) {
            let changed = diagonal.saturating_add(usize::from(left != right));
            before = changed
                .min(above.saturating_add(1))
                .min(before.saturating_add(1));
            diagonal = *above;
            next.push(before);
        }
        row = next;
    }
    row.last().copied().unwrap_or_default()
}

/// Everything wrong with a script, in source order.
pub fn lint(source: &str, libraries: &Libraries) -> Vec<Diagnostic> {
    let positions = Positions { source };
    let sources = match sources(source, libraries) {
        Ok(sources) => sources,
        Err(error) => {
            return vec![positions.diagnostic(Severity::Error, "source", error, (0, 0))];
        }
    };
    let analysis = analyze(&sources, ROOT, &options(true));
    let Some(module) = analysis.module_named(ROOT) else {
        return analysis
            .diagnostics
            .iter()
            .map(|found| convert(found, None, &sources, &positions))
            .collect();
    };
    // After a syntax error the analysis guesses on; the compiler stops there,
    // so what only the analysis complains about is a consequence.
    let is_error = |found: &&morrow::Diagnostic| found.severity == morrow::Severity::Error;
    let causes: Option<Vec<morrow::Diagnostic>> = analysis
        .diagnostics
        .iter()
        .find(is_error)
        .and_then(|_| compile_with_options(&sources, ROOT, &options(true)).err())
        .map(morrow::CompileError::into_diagnostics);
    let is_cause = |found: &&morrow::Diagnostic| {
        !is_error(found)
            || causes.as_ref().is_none_or(|causes| {
                causes
                    .iter()
                    .any(|cause| cause.code == found.code && cause.span == found.span)
            })
    };
    let mut diagnostics: Vec<Diagnostic> = analysis
        .diagnostics
        .iter()
        .filter(is_cause)
        .map(|found| convert(found, Some(module), &sources, &positions))
        .collect();
    let mut problems = unused_handlers(module);
    if !crate::automations::tooling::has_errors(&diagnostics)
        && let Ok(program) = compile_with_options(&sources, ROOT, &options(false))
    {
        problems.extend(self::problems(&program));
    }
    diagnostics.extend(problems.into_iter().map(|problem| {
        let symbol = module.symbols.iter().find(|symbol| {
            symbol.name == problem.name
                && matches!(symbol.kind, SymbolKind::Function | SymbolKind::ExternFn)
        });
        let span = symbol.map_or((0, 0), |symbol| bytes(symbol.def_span));
        positions.diagnostic(problem.severity, problem.code, problem.message, span)
    }));
    diagnostics.sort_by_key(|diagnostic| (diagnostic.start, diagnostic.end));
    diagnostics
}

fn bytes(span: Span) -> (usize, usize) {
    let offset = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
    (offset(span.start), offset(span.end))
}

/// A compiler diagnostic as the editor shows it. One about a library
/// points at the import that brings the library in.
fn convert(
    found: &morrow::Diagnostic,
    module: Option<&ModuleAnalysis>,
    sources: &SourceSet,
    positions: &Positions<'_>,
) -> Diagnostic {
    let severity = match found.severity {
        morrow::Severity::Error => Severity::Error,
        morrow::Severity::Warning => Severity::Warning,
    };
    let mut message = found.message.clone();
    if let Some(hint) = &found.hint {
        message.push_str("; ");
        message.push_str(hint);
    }
    let file = sources.get_by_id(found.span.source);
    let elsewhere = file.filter(|file| file.name != ROOT);
    if let Some(library) = elsewhere {
        let line = Positions {
            source: &library.text,
        }
        .line(bytes(found.span).0);
        let span = module
            .and_then(|module| {
                module
                    .imports
                    .iter()
                    .find(|import| import.module_name == library.name)
            })
            .map_or((0, 0), |import| bytes(import.span));
        return positions.diagnostic(
            severity,
            found.code,
            format!("in the library `{}`, line {line}: {message}", library.name),
            span,
        );
    }
    let mut diagnostic = positions.diagnostic(severity, found.code, message, bytes(found.span));
    diagnostic.fix = found
        .fixes
        .iter()
        .find(|fix| {
            fix.applicability != Applicability::HasPlaceholders
                && fix
                    .edits
                    .iter()
                    .all(|edit| edit.span.source == found.span.source)
        })
        .map(|fix| Fix {
            title: fix.title.clone(),
            edits: fix
                .edits
                .iter()
                .map(|edit| {
                    let (start, end) = bytes(edit.span);
                    Edit {
                        start: positions.utf16(start),
                        end: positions.utf16(end),
                        text: edit.new_text.clone(),
                    }
                })
                .collect(),
        });
    diagnostic
}

/// The script in Morrow's standard layout, or its syntax errors.
pub fn format(source: &str) -> Result<String, Vec<Diagnostic>> {
    format_source(source).map_err(|errors| {
        let positions = Positions { source };
        errors
            .iter()
            .map(|error| convert(error, None, &SourceSet::new(), &positions))
            .collect()
    })
}

/// The functions other scripts can use, for a library.
pub fn library_exports(program: &Program) -> Vec<String> {
    let mut names: Vec<String> = program
        .funcs
        .iter()
        .filter(|function| {
            function.is_export && !HANDLERS.iter().any(|handler| handler.name == function.name)
        })
        .map(|function| function.name.clone())
        .collect();
    names.sort();
    names
}

/// The result of one `test` block in a script.
#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Runs the `test` blocks of a script that compiles. Tests never reach
/// Sideporch: they answer host functions themselves, with `mock`.
///
/// # Errors
///
/// Fails, and runs none of them, if one of the tests doesn't compile.
pub fn run_tests(source: &str, libraries: &Libraries) -> Result<Vec<TestResult>, String> {
    let program = compile_with_options(&sources(source, libraries)?, ROOT, &options(true))
        .map_err(|_| first_error(source, libraries))?;
    Ok(
        run_tests_with(&program, limits(TEST_FUEL), &FuzzOptions::sample())
            .results
            .iter()
            .map(|result| TestResult {
                name: result.name.clone(),
                passed: result.passed,
                error: (!result.passed).then(|| failure(&program, result)),
            })
            .collect(),
    )
}

/// Why a test failed, with the values a failed `assert_eq` compared.
fn failure(program: &Program, result: &TestCaseResult) -> String {
    let Some(trap) = &result.trap else {
        return "the test checked nothing: its assumptions never held".to_owned();
    };
    let case = result.fuzz.as_ref().and_then(|fuzz| fuzz.failure.as_ref());
    let input = case.map_or_else(String::new, |case| {
        format!(" (with the input {})", case.minimized_json)
    });
    let compared = (trap.kind == TrapKind::AssertionFailed)
        .then(|| {
            let test = program.tests.iter().find(|test| test.name == result.name)?;
            let args = case.map_or(&[][..], |case| case.minimized_args.as_slice());
            let detail = capture_assertion_detail(program, test.func_idx, args, limits(TEST_FUEL))?;
            Some((detail.left?, detail.right?))
        })
        .flatten();
    match compared {
        Some((left, right)) => format!("{}: {left} is not {right}{input}", explain(trap)),
        None => format!("{}{input}", explain(trap)),
    }
}

/// The libraries a script imports.
pub fn libraries_required(source: &str) -> Vec<String> {
    let names: BTreeSet<String> = analyzed(source)
        .into_iter()
        .flat_map(|module| module.imports)
        .map(|import| import.module_name)
        .filter(|name| name != "sideporch" && !name.starts_with("std."))
        .collect();
    names.into_iter().collect()
}

/// The secrets a script reads, where it names them directly.
pub fn secrets_used(source: &str) -> Vec<String> {
    let names: BTreeSet<String> = analyzed(source)
        .into_iter()
        .flat_map(|module| module.refs)
        .filter(|found| found.target_module == "sideporch" && found.target_name == "secret")
        .filter_map(|found| {
            let after = source.get(bytes(found.span).1..)?.trim_start();
            let name = after.strip_prefix('(')?.trim_start().strip_prefix('"')?;
            let (name, _) = name.split_once('"')?;
            (!name.is_empty() && !name.contains('\\')).then(|| name.to_owned())
        })
        .collect();
    names.into_iter().collect()
}

/// What the compiler knows about the script alone.
fn analyzed(source: &str) -> Option<ModuleAnalysis> {
    let sources = sources(source, &Libraries::default()).ok()?;
    analyze(&sources, ROOT, &options(false))
        .modules
        .into_iter()
        .find(|module| module.module_name == ROOT)
}

/// Everything an agent needs to write Morrow scripts, as Markdown.
pub fn reference() -> String {
    format!(
        "{GUIDE}\n{}\n## The `sideporch` module\n\n```morrow\n{INTERFACE}```\n",
        handlers_reference()
    )
}

/// The functions Sideporch calls, as Markdown.
pub fn handlers_reference() -> String {
    let mut text = String::from("## Functions Sideporch calls\n\n");
    for handler in &HANDLERS {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "- `{}`: {}",
            handler.declaration(),
            handler.description
        );
    }
    text.push('\n');
    text.push_str(LIMITS);
    text.push('\n');
    text
}

pub const LIMITS: &str = "Each call may use 20,000,000 units of fuel, which count the steps a script takes, post 20 messages or reactions and make 10 HTTP requests; a script may use 16 MB of memory. Scripts have no file or process access, and reach the network only through `sideporch.fetch`.";

/// What the editor suggests after `sideporch.`, or as a whole handler.
#[derive(Debug, Clone, Serialize)]
pub struct Completion {
    pub name: String,
    /// `function`, `record`, `enum` or `handler`.
    pub kind: &'static str,
    /// The declaration.
    pub signature: String,
    pub doc: String,
    /// The text to insert, with `$0` where the cursor goes.
    pub snippet: String,
}

/// What a script may do, before it ever runs. `None` if it doesn't
/// compile.
pub fn permissions(source: &str, libraries: &Libraries) -> Option<Vec<Permission>> {
    compile(source, libraries)
        .ok()
        .map(|program| super::permissions(&program))
}

/// Sideporch's host functions, records and handlers.
pub fn completions() -> &'static [Completion] {
    static COMPLETIONS: LazyLock<Vec<Completion>> = LazyLock::new(|| {
        let handlers = HANDLERS.iter().map(|handler| Completion {
            name: handler.name.to_owned(),
            kind: "handler",
            signature: handler.declaration(),
            doc: handler.description.to_owned(),
            snippet: format!("{} {{\n    $0\n}}", handler.declaration()),
        });
        handlers.chain(interface_items()).collect()
    });
    &COMPLETIONS
}

fn interface_items() -> Vec<Completion> {
    let mut sources = SourceSet::new();
    if sources.add("sideporch", INTERFACE).is_err() {
        return Vec::new();
    }
    let analysis = analyze(&sources, "sideporch", &options(false));
    let Some(module) = analysis.module_named("sideporch") else {
        return Vec::new();
    };
    module
        .symbols
        .iter()
        .filter(|symbol| symbol.public && symbol.impl_of.is_none())
        .filter_map(|symbol| {
            let kind = match symbol.kind {
                SymbolKind::ExternFn => "function",
                SymbolKind::Record => "record",
                SymbolKind::Enum => "enum",
                _ => return None,
            };
            let (start, end) = bytes(symbol.full_span);
            let declaration = INTERFACE.get(start..end).unwrap_or(&symbol.detail);
            Some(Completion {
                name: symbol.name.clone(),
                kind,
                signature: declaration.trim().to_owned(),
                doc: symbol.doc.clone().unwrap_or_default(),
                snippet: match kind {
                    "enum" => format!("{}::$0", symbol.name),
                    _ => format!("{}($0)", symbol.name),
                },
            })
        })
        .collect()
}
