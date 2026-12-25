//! Quoted replies: a message that answers another one in the same
//! conversation and shows a short piece of it.
//!
//! Only the reference is stored, never the quoted text. What a quote shows
//! is read from the original each time, so an edit changes it and a
//! deletion removes it. That also keeps other people's words out of the
//! search index, the API and other servers, which get the reference alone.

use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    error::{AppError, AppResult},
    files, markdown, markup,
    store::Message,
    webhook::Attachment,
};

/// Most characters of the original a quote shows; the page cuts it to two
/// lines.
const EXCERPT_CHARS: usize = 200;
/// How much of a message is read to make an excerpt. More than an excerpt,
/// since markup such as link targets doesn't show.
const SOURCE_CHARS: i64 = 2000;

/// What a message answers, as it's stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quoting {
    /// A message in the same conversation.
    Message(i64),
    /// A message that has been deleted since.
    Deleted,
    /// A message another server never sent here.
    Unavailable,
}

impl Quoting {
    /// The `quotes` and `quoted_id` columns.
    pub const fn columns(quoting: Option<Self>) -> (i64, Option<i64>) {
        match quoting {
            None => (0, None),
            Some(Self::Message(id)) => (1, Some(id)),
            Some(Self::Deleted) => (1, None),
            Some(Self::Unavailable) => (2, None),
        }
    }

    /// Reads the columns back. `id` is the original if it still exists.
    pub const fn from_columns(quotes: i64, id: Option<i64>) -> Option<Self> {
        match (quotes, id) {
            (0, _) => None,
            (1, Some(id)) => Some(Self::Message(id)),
            (1, None) => Some(Self::Deleted),
            _ => Some(Self::Unavailable),
        }
    }
}

/// What a message about to be stored answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answering {
    /// The message someone picked just now. Sending is refused unless it
    /// can be quoted.
    Picked(i64),
    /// What a scheduled message, or one from another server, answered when
    /// it was written. It's stored even if the original is gone by now.
    Earlier(Quoting),
}

/// What a message answers, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quote {
    Message(Original),
    Deleted,
    Unavailable,
}

/// The message a quote points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub id: i64,
    /// Who wrote it. Empty, like `text`, until [`hydrate`] fills it in.
    pub author: String,
    /// The start of it as plain text, or what it is, such as `Image`.
    pub text: String,
}

impl From<Quoting> for Quote {
    fn from(quoting: Quoting) -> Self {
        match quoting {
            Quoting::Message(id) => Self::Message(Original {
                id,
                author: String::new(),
                text: String::new(),
            }),
            Quoting::Deleted => Self::Deleted,
            Quoting::Unavailable => Self::Unavailable,
        }
    }
}

impl Quote {
    /// The reference as the API gives it, without the original's text.
    pub fn to_json(&self) -> serde_json::Value {
        let id = match self {
            Self::Message(original) => Some(original.id),
            Self::Deleted | Self::Unavailable => None,
        };
        serde_json::json!({ "id": id, "deleted": *self == Self::Deleted })
    }
}

/// Whether a message in `channel_id`, and in the thread `parent_id` if it's
/// a reply, may quote `id`: the same people see both in the same place.
pub fn quotable(
    conn: &Connection,
    channel_id: i64,
    parent_id: Option<i64>,
    id: i64,
) -> AppResult<bool> {
    // A thread's messages are its start and the replies to it.
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1 AND channel_id = ?2 AND deleted_at IS NULL
             AND (parent_id IS ?3 OR (?3 IS NOT NULL AND id = ?3)))",
        params![id, channel_id, parent_id],
        |row| row.get(0),
    )?)
}

/// What to store for a message that answers `answering`. The refusal never
/// says whether the message exists somewhere else.
pub fn settle(
    conn: &Connection,
    channel_id: i64,
    parent_id: Option<i64>,
    answering: Answering,
) -> AppResult<Quoting> {
    match answering {
        Answering::Picked(id) => {
            if quotable(conn, channel_id, parent_id, id)? {
                Ok(Quoting::Message(id))
            } else {
                Err(AppError::bad_request(
                    "The message you're replying to was deleted or isn't in this conversation. Cancel the reply to send your message on its own.",
                ))
            }
        }
        Answering::Earlier(Quoting::Message(id)) if !quotable(conn, channel_id, parent_id, id)? => {
            Ok(Quoting::Deleted)
        }
        Answering::Earlier(quoting) => Ok(quoting),
    }
}

/// Fills in what the quotes of already loaded messages show, with one
/// query for all of them.
pub fn hydrate(conn: &Connection, messages: &mut [Message]) -> AppResult<()> {
    let ids: Vec<i64> = messages
        .iter()
        .filter_map(|message| match &message.quote {
            Some(Quote::Message(original)) => Some(original.id),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let originals = originals(conn, &ids)?;
    for message in messages {
        if let Some(Quote::Message(original)) = &message.quote {
            message.quote = Some(
                originals
                    .iter()
                    .find(|found| found.id == original.id)
                    .map_or(Quote::Deleted, |found| Quote::Message(found.clone())),
            );
        }
    }
    Ok(())
}

/// What a quote of `id` shows, if it can be quoted.
pub fn original(conn: &Connection, id: i64) -> AppResult<Option<Original>> {
    Ok(originals(conn, &[id])?.pop())
}

fn originals(conn: &Connection, ids: &[i64]) -> AppResult<Vec<Original>> {
    let ids = serde_json::to_string(ids).map_err(AppError::internal)?;
    let mut statement = conn.prepare_cached(
        "SELECT q.id, COALESCE(u.display_name, q.bot_name, 'Former member'), substr(q.body, 1, ?2),
                (q.webhook_id IS NOT NULL OR q.slack_format), q.gif IS NOT NULL, q.poll IS NOT NULL, q.attachments,
                (SELECT json_group_array(json_array(f.name, f.mime)) FROM message_files mf
                 JOIN files f ON f.id = mf.file_id WHERE mf.message_id = q.id)
         FROM messages q LEFT JOIN users u ON u.id = q.user_id
         WHERE q.id IN (SELECT value FROM json_each(?1)) AND q.deleted_at IS NULL",
    )?;
    let rows = statement.query_map(params![ids, SOURCE_CHARS], |row| {
        let attachments: Option<String> = row.get(6)?;
        let files: String = row.get(7)?;
        Ok(Original {
            id: row.get(0)?,
            author: row.get(1)?,
            text: excerpt(&Source {
                body: row.get(2)?,
                slack_format: row.get(3)?,
                gif: row.get(4)?,
                poll: row.get(5)?,
                attachments: attachments
                    .and_then(|json| serde_json::from_str(&json).ok())
                    .unwrap_or_default(),
                files: serde_json::from_str(&files).unwrap_or_default(),
            }),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What the quotes of `id` show now, if `quoted` says it has any.
pub fn shown(conn: &Connection, id: i64, quoted: bool) -> AppResult<Option<Quote>> {
    if !quoted {
        return Ok(None);
    }
    Ok(Some(
        original(conn, id)?.map_or(Quote::Deleted, Quote::Message),
    ))
}

/// Whether some message quotes `id`, so the pages showing it need to hear
/// about a change to it.
pub fn is_quoted(conn: &Connection, id: i64) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM messages WHERE quoted_id = ?1 LIMIT 1",
            [id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// What an excerpt is made from.
#[derive(Default)]
struct Source {
    body: String,
    slack_format: bool,
    gif: bool,
    poll: bool,
    attachments: Vec<Attachment>,
    /// The name and type of each file.
    files: Vec<(String, String)>,
}

/// The start of a message as one line of plain text, or what the message
/// is when it has no text.
fn excerpt(source: &Source) -> String {
    let text = shorten(&plain_text(&source.body, source.slack_format));
    if !text.is_empty() {
        return if source.poll {
            format!("Poll: {text}")
        } else {
            text
        };
    }
    if source.gif {
        return "GIF".to_owned();
    }
    if let Some(label) = files_label(&source.files) {
        return label;
    }
    source
        .attachments
        .iter()
        .flat_map(Attachment::searchable_text)
        .map(|text| shorten(&plain_text(&text, true)))
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| "Message".to_owned())
}

/// What a message that is only files says: `Image`, `3 videos`,
/// `File: plan.pdf` or `2 files`.
fn files_label(files: &[(String, String)]) -> Option<String> {
    let (name, _) = files.first()?;
    let all = |kind: fn(&str) -> bool| files.iter().all(|(_, mime)| kind(mime));
    let count = files.len();
    Some(match (all(files::is_image), all(files::is_video)) {
        (true, _) if count == 1 => "Image".to_owned(),
        (true, _) => format!("{count} images"),
        (_, true) if count == 1 => "Video".to_owned(),
        (_, true) => format!("{count} videos"),
        _ if count == 1 => format!("File: {}", shorten(name)),
        _ => format!("{count} files"),
    })
}

/// The first characters of `text` on one line.
fn shorten(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = line.chars().take(EXCERPT_CHARS).collect();
    if short.len() < line.len() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

/// The words of a message without its markup: what the rendered message
/// says, without its HTML.
fn plain_text(body: &str, slack_format: bool) -> String {
    let ctx = markup::Context::default();
    let html = if slack_format {
        markup::render(body, &ctx)
    } else {
        markdown::render(body, &ctx)
    };
    let mut text = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some((before, tag)) = rest.split_once('<') {
        text.push_str(before);
        let (tag, after) = tag.split_once('>').unwrap_or((tag, ""));
        // Blocks and line breaks part words; emphasis and links don't.
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();
        if !matches!(
            name,
            "a" | "abbr" | "code" | "del" | "em" | "i" | "s" | "span" | "strong" | "sup"
        ) {
            text.push(' ');
        }
        rest = after;
    }
    text.push_str(rest);
    unescape(&text)
}

/// Undoes the escapes the renderers write. `&amp;` goes last, so text that
/// spells out an escape stays as it was written.
fn unescape(text: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.to_owned(), |text, (escape, character)| {
        text.replace(escape, character)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(body: &str) -> String {
        excerpt(&Source {
            body: body.to_owned(),
            ..Source::default()
        })
    }

    fn file(name: &str, mime: &str) -> (String, String) {
        (name.to_owned(), mime.to_owned())
    }

    #[test]
    fn excerpts_are_one_line_of_plain_text() {
        assert_eq!(
            text("**Deploy** is `done` :tada:\n\nSee [the notes](https://example.com/x)"),
            "Deploy is done 🎉 See the notes"
        );
        assert_eq!(text("- one\n- two\n\n> three"), "one two three");
        assert_eq!(text("```rust\nif a < b && c {}\n```"), "if a < b && c {}");
        assert_eq!(
            text("Try <b onclick=\"x()\">this</b> &lt; that's &amp;amp; more"),
            "Try <b onclick=\"x()\">this</b> < that's &amp; more"
        );
        assert_eq!(text("@ada and :own_emoji:"), "@ada and :own_emoji:");
    }

    #[test]
    fn slack_markup_loses_its_markers_too() {
        let source = Source {
            body: "*Build* <https://ci.example.com|#12> failed".to_owned(),
            slack_format: true,
            ..Source::default()
        };
        assert_eq!(excerpt(&source), "Build #12 failed");
    }

    #[test]
    fn long_messages_are_cut_between_characters() {
        let long = text(&"ä".repeat(5000));
        assert_eq!(long.chars().count(), EXCERPT_CHARS + 1);
        assert!(long.ends_with('…'));
        assert_eq!(text(&"a".repeat(EXCERPT_CHARS)).chars().count(), 200);
    }

    #[test]
    fn messages_without_text_say_what_they_are() {
        let label = |files: Vec<(String, String)>| {
            excerpt(&Source {
                files,
                ..Source::default()
            })
        };
        let image = || file("cat.png", "image/png");
        let video = || file("cat.mp4", "video/mp4");
        assert_eq!(label(vec![image()]), "Image");
        assert_eq!(label(vec![image(), image()]), "2 images");
        assert_eq!(label(vec![video()]), "Video");
        assert_eq!(label(vec![video(), video()]), "2 videos");
        assert_eq!(
            label(vec![file("plan.pdf", "application/pdf")]),
            "File: plan.pdf"
        );
        assert_eq!(label(vec![image(), video()]), "2 files");
        let gif = Source {
            gif: true,
            ..Source::default()
        };
        assert_eq!(excerpt(&gif), "GIF");
        let poll = Source {
            body: "Where do we eat?".to_owned(),
            poll: true,
            ..Source::default()
        };
        assert_eq!(excerpt(&poll), "Poll: Where do we eat?");
        assert_eq!(excerpt(&Source::default()), "Message");
    }

    #[test]
    fn webhook_messages_use_their_attachment() {
        let attachments = vec![Attachment {
            title: Some("*Deploy* finished".to_owned()),
            ..serde_json::from_str("{}").unwrap()
        }];
        assert_eq!(
            excerpt(&Source {
                attachments,
                ..Source::default()
            }),
            "Deploy finished"
        );
    }

    #[test]
    fn columns_read_back_as_they_were_written() {
        for quoting in [
            None,
            Some(Quoting::Message(7)),
            Some(Quoting::Deleted),
            Some(Quoting::Unavailable),
        ] {
            let (quotes, id) = Quoting::columns(quoting);
            assert_eq!(Quoting::from_columns(quotes, id), quoting);
        }
    }
}
