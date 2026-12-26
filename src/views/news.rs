//! What's new: what changed in each release up to this one.

use maud::{Markup, PreEscaped, html};

use super::{Shell, panel_page};
use crate::news::{Release, WEBSITE};

/// How many releases show in full; older ones open on request.
const OPEN: usize = 2;

pub fn news_page(shell: &Shell<'_>, releases: &[Release]) -> Markup {
    let admin = shell.user.is_admin;
    let (recent, older) = releases.split_at_checked(OPEN).unwrap_or((releases, &[]));
    panel_page(
        "What's new",
        shell,
        &html! { "What's new" },
        &html! {
            @for release in recent {
                article aria-labelledby={ "v" (release.version) } class="mb-10 border-b border-line pb-8 dark:border-night-line" {
                    h2 id={ "v" (release.version) } class="text-xl font-bold" { (name(release)) }
                    (date(release))
                    (body(release, admin))
                }
            }
            @if !older.is_empty() {
                h2 class="mb-2 text-lg font-bold" { "Before that" }
                @for release in older {
                    details class="border-b border-line py-2 last:border-b-0 dark:border-night-line" {
                        summary class="cursor-pointer py-1" {
                            span class="font-semibold" { (name(release)) }
                        }
                        (date(release))
                        (body(release, admin))
                    }
                }
            }
            p class="mt-8 text-sm text-muted dark:text-haint" {
                a href=(WEBSITE) class="underline" target="_blank" rel="noreferrer" { "The changelog on sideporch.app" }
                " has all of this too, also for versions newer than this server's."
            }
        },
    )
}

fn name(release: &Release) -> Markup {
    html! {
        "Sideporch " (release.version)
        @if let Some(title) = &release.title { ": " (title) }
    }
}

fn date(release: &Release) -> Markup {
    html! {
        @if let Some(date) = release.date {
            // Without a time element: the page script shows those in the
            // reader's time zone, and a release has a day, not a moment.
            p class="mt-0.5 text-sm text-muted dark:text-haint" { (date.strftime("%-d %B %Y")) }
        }
    }
}

fn body(release: &Release, admin: bool) -> Markup {
    html! {
        @if let Some(lead) = &release.lead { p class="mt-3" { (lead) } }
        @if admin && !release.before.is_empty() {
            div class="mt-4 rounded-lg border border-amber-300 bg-amber-50 px-3 py-2 dark:border-amber-800 dark:bg-amber-950" {
                h3 class="font-bold" { "Before you upgrade" }
                (list(&release.before))
            }
        }
        (group("New", &release.new))
        (group("Fixed", &release.fixed))
        @if admin {
            (group("For admins", &release.server))
            (group("Security", &release.security))
        }
    }
}

fn group(title: &str, items: &[String]) -> Markup {
    html! {
        @if !items.is_empty() {
            h3 class="mt-5 font-bold" { (title) }
            (list(items))
        }
    }
}

/// The items are inline Markdown.
fn list(items: &[String]) -> Markup {
    let text = items
        .iter()
        .map(|item| format!("- {item}"))
        .collect::<Vec<_>>()
        .join("\n");
    let html = crate::markdown::render(&text, &crate::markup::Context::default());
    html! { div class="rich mt-1" { (PreEscaped(html)) } }
}
