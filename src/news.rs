//! What changed in each release: the page What's new, and the dot at a
//! person's name after a larger update. The text is the website's changelog,
//! built into the program, so nothing is fetched to show it.

use std::sync::LazyLock;

use rusqlite::Connection;
use serde::Deserialize;

use crate::{error::AppResult, updates::Version};

const CHANGELOG: &str = include_str!("../website/data/changelog.toml");

/// Where the website shows the changelog.
pub const WEBSITE: &str = "https://sideporch.app/changelog/";

#[derive(Deserialize)]
struct Changelog {
    release: Vec<Entry>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Entry {
    version: String,
    date: Option<toml::value::Datetime>,
    title: Option<String>,
    lead: Option<String>,
    /// A picture for the website.
    #[serde(rename = "shot")]
    _shot: Option<String>,
    before: Vec<String>,
    new: Vec<String>,
    fixed: Vec<String>,
    security: Vec<String>,
    server: Vec<String>,
}

/// What changed in one release. Lists hold inline Markdown.
pub struct Release {
    pub version: Version,
    /// The day it came out, unless this is a build before that.
    pub date: Option<jiff::civil::Date>,
    /// Only for releases worth telling everyone about.
    pub title: Option<String>,
    pub lead: Option<String>,
    pub new: Vec<String>,
    pub fixed: Vec<String>,
    /// These three are for admins.
    pub before: Vec<String>,
    pub security: Vec<String>,
    pub server: Vec<String>,
}

impl Release {
    fn read(entry: Entry) -> Option<Self> {
        let date = entry.date.and_then(|date| date.date).and_then(|date| {
            let (month, day) = (i8::try_from(date.month).ok()?, i8::try_from(date.day).ok()?);
            jiff::civil::Date::new(i16::try_from(date.year).ok()?, month, day).ok()
        });
        Some(Self {
            version: Version::parse(&entry.version)?,
            date,
            title: entry.title,
            lead: entry.lead,
            new: entry.new,
            fixed: entry.fixed,
            before: entry.before,
            security: entry.security,
            server: entry.server,
        })
    }
}

static RELEASES: LazyLock<Vec<Release>> = LazyLock::new(|| {
    let current = Version::current();
    read(CHANGELOG)
        .unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the changelog");
            Vec::new()
        })
        .into_iter()
        // What the next release brings is written before it is out.
        .filter(|release| release.version <= current)
        .collect()
});

fn read(text: &str) -> Result<Vec<Release>, toml::de::Error> {
    let changelog: Changelog = toml::from_str(text)?;
    Ok(changelog
        .release
        .into_iter()
        .filter_map(Release::read)
        .collect())
}

/// Every release up to this one, newest first.
pub fn releases() -> &'static [Release] {
    &RELEASES
}

/// The newest release worth telling everyone about.
fn highlight() -> Option<&'static Release> {
    releases().iter().find(|release| release.title.is_some())
}

/// The version to point someone to: they had an account before it came out,
/// and haven't looked at What's new since.
pub fn unseen(seen: &str, created_at: i64) -> Option<Version> {
    let release = highlight()?;
    let came_out = release
        .date?
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_millisecond();
    let news = Version::parse(seen).is_none_or(|seen| seen < release.version);
    (news && created_at < came_out).then_some(release.version)
}

/// Remembers that someone looked at What's new.
pub fn mark_seen(conn: &Connection, user_id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET news_seen = ?2 WHERE id = ?1 AND news_seen != ?2",
        rusqlite::params![user_id, Version::current().to_string()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changelog_covers_this_version() {
        let all = read(CHANGELOG).unwrap();
        let listed = CHANGELOG.matches("[[release]]").count();
        assert_eq!(all.len(), listed, "every version reads like 1.2.3");
        assert!(
            all.windows(2).all(|pair| pair[0].version > pair[1].version),
            "newest first, each once"
        );
        let this = &releases()[0];
        assert_eq!(
            this.version,
            Version::current(),
            "add this release to website/data/changelog.toml"
        );
        assert!(this.date.is_some(), "give this release its date");
        for release in &all {
            let lists = [&release.new, &release.fixed, &release.server];
            assert!(
                release.lead.is_some() || lists.iter().any(|list| !list.is_empty()),
                "{} says nothing",
                release.version
            );
            assert!(
                release.date.is_some() || release.version > Version::current(),
                "{} needs its date",
                release.version
            );
        }
    }

    #[test]
    fn people_hear_once_about_a_release_newer_than_their_account() {
        let version = highlight().unwrap().version;
        assert_eq!(unseen("", 0), Some(version));
        assert_eq!(unseen("0.1.0", 0), Some(version));
        assert_eq!(unseen(&Version::current().to_string(), 0), None);
        assert_eq!(unseen("", crate::now_ms()), None);
    }
}
