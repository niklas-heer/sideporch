//! File uploads, downloads and custom emoji.
//!
//! File contents live on disk ([`crate::blobs`]), their metadata in the
//! database. Only PNG, JPEG, GIF and WebP images, and MP4, `QuickTime` and
//! `WebM` videos ([`video`]), recognised by their bytes rather than the
//! browser's claim, are shown inline; everything else downloads as an
//! attachment. Downloads are streamed from disk and answer range requests
//! ([`range`]), which browsers need to play videos.

mod range;
mod video;

use axum::{
    Form,
    body::Body,
    extract::{FromRequest, Multipart, Path, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use maud::Markup;
use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};

use crate::{
    AppState,
    auth::CurrentUser,
    error::{AppError, AppResult},
    now_ms,
    routes::shell_data,
    store, views,
};

pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_FILES: usize = 10;
pub const MAX_EMOJI_BYTES: usize = 256 * 1024;
/// Request body limit for routes that accept uploads.
pub const UPLOAD_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub struct Upload {
    pub name: String,
    pub data: Vec<u8>,
}

impl Upload {
    /// The image type from the file's first bytes, if it is a safe image.
    pub fn image_type(&self) -> Option<&'static str> {
        image_type(&self.data)
    }

    /// Width and height of a PNG, GIF, WebP or JPEG image.
    pub fn image_size(&self) -> Option<(u32, u32)> {
        image_size(&self.data)
    }

    pub fn kind(&self) -> Kind {
        kind_of(&self.data)
    }
}

/// What a file is, going by its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub mime: &'static str,
    /// The size a video is shown at.
    pub video_size: Option<(u32, u32)>,
}

/// Files that only download.
const NOT_SHOWN: Kind = Kind {
    mime: "application/octet-stream",
    video_size: None,
};

impl From<video::Video> for Kind {
    fn from(video: video::Video) -> Self {
        Self {
            mime: video.mime,
            video_size: Some((video.width, video.height)),
        }
    }
}

/// What `data` is. Never trusts a name or a claimed type.
pub fn kind_of(data: &[u8]) -> Kind {
    if let Some(mime) = image_type(data) {
        return Kind {
            mime,
            video_size: None,
        };
    }
    video::identify(&mut std::io::Cursor::new(data)).map_or(NOT_SHOWN, Kind::from)
}

/// Whether files of this type are shown as pictures.
pub fn is_image(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// Whether files of this type play in the conversation.
pub fn is_video(mime: &str) -> bool {
    matches!(mime, "video/mp4" | "video/quicktime" | "video/webm")
}

fn image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn u16_le(data: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u32::from(u16::from_le_bytes(bytes)))
}

fn u16_be(data: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u32::from(u16::from_be_bytes(bytes)))
}

fn u24_le(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(3)?)?;
    Some(
        bytes
            .iter()
            .rev()
            .fold(0_u32, |value, byte| (value << 8) | u32::from(*byte)),
    )
}

/// Width and height from an image's header.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(b"GIF8") {
        return Some((u16_le(data, 6)?, u16_le(data, 8)?));
    }
    if data.starts_with(b"\x89PNG") {
        let read = |at: usize| -> Option<u32> {
            Some(u32::from_be_bytes(
                data.get(at..at.checked_add(4)?)?.try_into().ok()?,
            ))
        };
        return Some((read(16)?, read(20)?));
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return match data.get(12..16)? {
            b"VP8X" => Some((
                u24_le(data, 24)?.checked_add(1)?,
                u24_le(data, 27)?.checked_add(1)?,
            )),
            b"VP8 " => Some((u16_le(data, 26)? & 0x3fff, u16_le(data, 28)? & 0x3fff)),
            b"VP8L" => {
                let bits = u32::from_le_bytes(data.get(21..25)?.try_into().ok()?);
                Some((
                    (bits & 0x3fff).checked_add(1)?,
                    ((bits >> 14) & 0x3fff).checked_add(1)?,
                ))
            }
            _ => None,
        };
    }
    if data.starts_with(b"\xff\xd8") {
        // Walk the segments to the frame header (SOF0 to SOF15, except DHT, JPG and DAC).
        let mut at = 2_usize;
        loop {
            if *data.get(at)? != 0xff {
                return None;
            }
            let marker = *data.get(at.checked_add(1)?)?;
            let length = usize::try_from(u16_be(data, at.checked_add(2)?)?).ok()?;
            if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
                let height = u16_be(data, at.checked_add(5)?)?;
                let width = u16_be(data, at.checked_add(7)?)?;
                return Some((width, height));
            }
            at = at.checked_add(2)?.checked_add(length)?;
        }
    }
    None
}

/// Keeps the last path component, drops control characters, and caps the length.
pub fn clean_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let name: String = base.chars().filter(|c| !c.is_control()).take(200).collect();
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        "file".to_owned()
    } else {
        name.to_owned()
    }
}

/// A message form, sent either as a plain form or as multipart with files.
pub struct MessageInput {
    pub body: String,
    pub parent_id: Option<i64>,
    /// The message this one answers.
    pub quote_id: Option<i64>,
    pub files: Vec<Upload>,
    /// A GIF from the GIF picker.
    pub gif: Option<crate::routes::GifPosted>,
    /// When to send the message instead of now, in words or as a local
    /// date and time.
    pub send_at: Option<String>,
    /// The browser's id for this send, so a retry is stored once.
    pub client_nonce: Option<String>,
}

#[derive(Deserialize)]
struct PlainMessage {
    #[serde(default)]
    body: String,
    parent_id: Option<i64>,
    #[serde(default, deserialize_with = "optional_id")]
    quote_id: Option<i64>,
    gif: Option<String>,
    gif_url: Option<String>,
    gif_title: Option<String>,
    gif_width: Option<u32>,
    gif_height: Option<u32>,
    send_at: Option<String>,
    client_nonce: Option<String>,
}

/// Reads the id of the message a form answers. The field is empty when it
/// answers none; anything else must be an id, so a reply never loses what
/// it answers without a word.
pub fn optional_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i64>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
    parse_id(&text).map_err(serde::de::Error::custom)
}

fn parse_id(text: &str) -> Result<Option<i64>, AppError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .map(Some)
        .map_err(|_| AppError::bad_request("The message you're replying to isn't valid."))
}

/// A send's id, if it has one, which must have the shape a browser makes.
fn send_id(nonce: Option<String>) -> Result<Option<String>, AppError> {
    match nonce {
        Some(nonce) if !crate::messages::valid_client_nonce(&nonce) => Err(AppError::bad_request(
            "That send has an invalid id. Send it again.",
        )),
        nonce => Ok(nonce),
    }
}

impl FromRequest<AppState> for MessageInput {
    type Rejection = AppError;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let multipart = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("multipart/form-data"));
        if !multipart {
            let Form(plain) = Form::<PlainMessage>::from_request(request, state)
                .await
                .map_err(|rejection| AppError::bad_request(rejection.body_text()))?;
            return Ok(Self {
                body: plain.body,
                parent_id: plain.parent_id,
                quote_id: plain.quote_id,
                files: Vec::new(),
                client_nonce: send_id(plain.client_nonce)?,
                gif: plain
                    .gif
                    .filter(|gif| !gif.is_empty())
                    .map(|id| crate::routes::GifPosted {
                        id,
                        url: plain.gif_url,
                        title: plain.gif_title,
                        width: plain.gif_width,
                        height: plain.gif_height,
                    }),
                send_at: plain.send_at.filter(|when| !when.trim().is_empty()),
            });
        }
        let mut form = Multipart::from_request(request, state)
            .await
            .map_err(|rejection| AppError::bad_request(rejection.body_text()))?;
        let mut input = Self {
            body: String::new(),
            parent_id: None,
            quote_id: None,
            files: Vec::new(),
            gif: None,
            send_at: None,
            client_nonce: None,
        };
        while let Some(field) = form.next_field().await.map_err(bad_upload)? {
            match field.name().unwrap_or_default() {
                "body" => input.body = field.text().await.map_err(bad_upload)?,
                "client_nonce" => {
                    input.client_nonce = Some(field.text().await.map_err(bad_upload)?);
                }
                "send_at" => {
                    let when = field.text().await.map_err(bad_upload)?;
                    input.send_at = Some(when).filter(|when| !when.trim().is_empty());
                }
                "parent_id" => {
                    let text = field.text().await.map_err(bad_upload)?;
                    input.parent_id = text.trim().parse().ok();
                }
                "quote_id" => {
                    input.quote_id = parse_id(&field.text().await.map_err(bad_upload)?)?;
                }
                "files" => {
                    let name = clean_file_name(field.file_name().unwrap_or("file"));
                    let data = field.bytes().await.map_err(bad_upload)?;
                    if data.is_empty() {
                        continue;
                    }
                    if data.len() > MAX_FILE_BYTES {
                        return Err(AppError::bad_request("Files can be at most 25 MB."));
                    }
                    if input.files.len() >= MAX_FILES {
                        return Err(AppError::bad_request("Attach at most 10 files at a time."));
                    }
                    input.files.push(Upload {
                        name,
                        data: data.to_vec(),
                    });
                }
                _ => {}
            }
        }
        input.client_nonce = send_id(input.client_nonce)?;
        Ok(input)
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "used as a `map_err` callback"
)]
fn bad_upload(error: axum::extract::multipart::MultipartError) -> AppError {
    AppError::bad_request(format!("The upload failed: {}", error.body_text()))
}

/// Stores uploads for `user_id` and returns their ids, ready to attach.
pub async fn store_uploads(
    state: &AppState,
    user_id: i64,
    uploads: Vec<Upload>,
) -> AppResult<Vec<i64>> {
    if uploads.is_empty() {
        return Ok(Vec::new());
    }
    let now = now_ms();
    let stored = write_blobs(state, uploads).await?;
    state
        .db
        .call(move |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let ids = stored
                .iter()
                .map(|(upload, sha256)| {
                    store::insert_file(
                        &tx,
                        &store::NewFile {
                            name: &upload.name,
                            kind: upload.kind(),
                            sha256,
                            size: upload.data.len(),
                        },
                        user_id,
                        now,
                    )
                })
                .collect::<AppResult<Vec<_>>>()?;
            tx.commit()?;
            Ok(ids)
        })
        .await
}

/// Writes uploads to disk and pairs each with its hash.
pub async fn write_blobs(
    state: &AppState,
    uploads: Vec<Upload>,
) -> AppResult<Vec<(Upload, String)>> {
    let blobs = state.blobs.clone();
    tokio::task::spawn_blocking(move || {
        uploads
            .into_iter()
            .map(|upload| {
                let hash = blobs.put(&upload.data)?;
                Ok((upload, hash))
            })
            .collect::<AppResult<Vec<_>>>()
    })
    .await
    .map_err(AppError::internal)?
}

/// Serves a file, or the part of it the browser asks for, to someone who
/// may see it.
pub async fn download(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(file_id): Path<i64>,
    method: Method,
    request: HeaderMap,
) -> AppResult<Response> {
    let user_id = user.id;
    let file = state
        .db
        .call(move |conn| store::readable_file(conn, file_id, user_id))
        .await?
        .ok_or(AppError::NotFound)?;
    let inline = is_image(&file.mime) || is_video(&file.mime);
    let disposition = format!(
        "{}; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        percent_encode(&file.name)
    );
    // Named by its contents, so the hash says exactly when a file is the same.
    let etag = format!("\"{}\"", file.sha256);
    let (mut contents, size) = state.blobs.open_file(&file.sha256).await?;
    let known = request
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|tags| tags.split(',').any(|tag| tag.trim() == etag));
    // Ranges belong to GET; HEAD describes the whole file.
    let wanted = if method == Method::GET {
        range::wanted(&request, &etag, size)
    } else {
        range::Wanted::Whole
    };
    let mut response = if known {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        match wanted {
            range::Wanted::Whole => sized(StatusCode::OK, streamed(contents, size), size),
            range::Wanted::Part { start, end } => {
                contents
                    .seek(std::io::SeekFrom::Start(start))
                    .await
                    .map_err(AppError::internal)?;
                let length = end.saturating_sub(start).saturating_add(1);
                let mut part = sized(
                    StatusCode::PARTIAL_CONTENT,
                    streamed(contents, length),
                    length,
                );
                part.headers_mut().insert(
                    header::CONTENT_RANGE,
                    HeaderValue::from_str(&format!("bytes {start}-{end}/{size}"))
                        .map_err(AppError::internal)?,
                );
                part
            }
            range::Wanted::Impossible => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
            )
                .into_response(),
        }
    };
    let headers = response.headers_mut();
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).map_err(AppError::internal)?,
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&file.mime)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).map_err(AppError::internal)?,
    );
    // A file's bytes never change, but it must stay private to this browser.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(if is_video(&file.mime) {
            // Opened on its own, a video is a page that loads itself, which
            // takes this server's origin. It still can't run scripts.
            "sandbox allow-same-origin; default-src 'none'; media-src 'self'; style-src 'unsafe-inline'"
        } else {
            // Browsers centre an image opened on its own with a style.
            "sandbox; default-src 'none'; style-src 'unsafe-inline'"
        }),
    );
    Ok(response)
}

fn sized(status: StatusCode, body: Body, length: u64) -> Response {
    (status, [(header::CONTENT_LENGTH, length.to_string())], body).into_response()
}

/// How much of a file is in memory at a time while it is sent.
const CHUNK: usize = 64 * 1024;

/// The next `length` bytes of `file`, read as the browser takes them.
fn streamed(file: tokio::fs::File, length: u64) -> Body {
    Body::from_stream(futures_util::stream::try_unfold(
        file.take(length),
        |mut file| async move {
            let mut chunk = Vec::with_capacity(CHUNK);
            let read = file.read_buf(&mut chunk).await?;
            Ok::<_, std::io::Error>((read > 0).then_some((chunk, file)))
        },
    ))
}

/// Set once every file from before videos were recognised has been looked
/// at; until then, the last file id that was.
const VIDEO_SCAN: &str = "files.video_scan";
const VIDEO_SCAN_DONE: &str = "done";

/// Finds the videos among files stored before Sideporch recognised them,
/// in the background and once per server. Only headers are read, and an
/// interrupted scan continues where it stopped.
pub fn recognise_older_videos(state: AppState) {
    tokio::spawn(async move {
        if let Err(error) = scan_for_videos(&state).await {
            tracing::warn!(%error, "could not look for videos among older files");
        }
    });
}

async fn scan_for_videos(state: &AppState) -> AppResult<()> {
    let mut found = 0_usize;
    loop {
        let batch = state
            .db
            .call(|conn| {
                let progress = store::setting(conn, VIDEO_SCAN)?.unwrap_or_default();
                if progress == VIDEO_SCAN_DONE {
                    return Ok(None);
                }
                store::unrecognised_files(conn, progress.parse().unwrap_or(0), 100).map(Some)
            })
            .await?;
        let Some(batch) = batch else {
            break;
        };
        let last = batch.last().map(|file| file.id);
        let blobs = state.blobs.clone();
        let videos = tokio::task::spawn_blocking(move || {
            batch
                .into_iter()
                .filter_map(|file| {
                    let contents = std::fs::File::open(blobs.path(&file.sha256).ok()?).ok()?;
                    let kind = video::identify(&mut std::io::BufReader::new(contents))
                        .map_or(NOT_SHOWN, Kind::from);
                    // Another server's word that something is a video isn't enough.
                    (kind != NOT_SHOWN || is_video(&file.mime)).then_some((file.id, kind))
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(AppError::internal)?;
        found = found.saturating_add(videos.len());
        state
            .db
            .call(move |conn| {
                let tx =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                for (id, kind) in &videos {
                    store::set_file_kind(&tx, *id, *kind)?;
                }
                let progress = last.map_or_else(|| VIDEO_SCAN_DONE.to_owned(), |id| id.to_string());
                store::set_setting(&tx, VIDEO_SCAN, &progress)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
    }
    if found > 0 {
        tracing::info!(found, "older videos now play in their conversations");
    }
    Ok(())
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

// Custom emoji

pub async fn emoji_page(user: CurrentUser, State(state): State<AppState>) -> AppResult<Markup> {
    render_emoji_page(&state, &user, None).await
}

async fn render_emoji_page(
    state: &AppState,
    user: &CurrentUser,
    error: Option<&str>,
) -> AppResult<Markup> {
    let emoji = state.db.call(|conn| store::custom_emoji(conn)).await?;
    let sidebar = shell_data(state, user.id).await?;
    let shell = views::Shell {
        user,
        sidebar: &sidebar,
        current: None,
    };
    Ok(views::emoji::page(&shell, &emoji, error))
}

fn valid_emoji_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '+'))
}

pub async fn add_emoji(
    user: CurrentUser,
    State(state): State<AppState>,
    mut form: Multipart,
) -> AppResult<Response> {
    user.require(crate::community::Permission::AddEmoji)?;
    let mut name = String::new();
    let mut image: Option<Upload> = None;
    while let Some(field) = form.next_field().await.map_err(bad_upload)? {
        match field.name().unwrap_or_default() {
            "name" => {
                name = field
                    .text()
                    .await
                    .map_err(bad_upload)?
                    .trim()
                    .trim_matches(':')
                    .to_lowercase();
            }
            "image" => {
                let file_name = clean_file_name(field.file_name().unwrap_or("emoji"));
                let data = field.bytes().await.map_err(bad_upload)?;
                image = Some(Upload {
                    name: file_name,
                    data: data.to_vec(),
                });
            }
            _ => {}
        }
    }
    let error = if !valid_emoji_name(&name) {
        Some("Use 1 to 32 lowercase letters, numbers, dashes, underscores or plus signs.")
    } else if image
        .as_ref()
        .is_none_or(|image| image.image_type().is_none())
    {
        Some("Choose a PNG, JPEG, GIF or WebP image.")
    } else if image
        .as_ref()
        .is_some_and(|image| image.data.len() > MAX_EMOJI_BYTES)
    {
        Some("Emoji images can be at most 256 kB.")
    } else {
        None
    };
    if let Some(error) = error {
        return Ok((
            StatusCode::BAD_REQUEST,
            render_emoji_page(&state, &user, Some(error)).await?,
        )
            .into_response());
    }
    let Some(image) = image else {
        return Err(AppError::bad_request("Choose an image."));
    };
    let user_id = user.id;
    let now = now_ms();
    let mut written = write_blobs(&state, vec![image]).await?;
    let (image, sha256) = written
        .pop()
        .ok_or_else(|| AppError::internal("the emoji image was not stored"))?;
    let added = state
        .db
        .call(move |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let ctx = store::render_context(&tx)?;
            if ctx.has_emoji(&name) {
                return Ok(false);
            }
            let file_id = store::insert_file(
                &tx,
                &store::NewFile {
                    name: &image.name,
                    kind: image.kind(),
                    sha256: &sha256,
                    size: image.data.len(),
                },
                user_id,
                now,
            )?;
            store::add_custom_emoji(&tx, &name, file_id, user_id, now)?;
            tx.commit()?;
            Ok(true)
        })
        .await?;
    if !added {
        let page = render_emoji_page(
            &state,
            &user,
            Some("An emoji with that name already exists."),
        )
        .await?;
        return Ok((StatusCode::BAD_REQUEST, page).into_response());
    }
    Ok(Redirect::to("/emoji").into_response())
}

pub async fn delete_emoji(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> AppResult<Response> {
    let user_id = user.id;
    let is_admin = user.is_admin;
    state
        .db
        .call(move |conn| {
            let allowed = store::custom_emoji(conn)?
                .into_iter()
                .any(|emoji| emoji.name == name && (is_admin || emoji.created_by == Some(user_id)));
            if !allowed {
                return Err(AppError::Forbidden);
            }
            store::delete_custom_emoji(conn, &name)
        })
        .await?;
    Ok(Redirect::to("/emoji").into_response())
}

#[cfg(test)]
mod tests {
    use super::{Kind, clean_file_name, image_size, kind_of, percent_encode};

    #[test]
    fn recognises_images_by_content_only() {
        let kind = |mime| Kind {
            mime,
            video_size: None,
        };
        assert_eq!(kind_of(b"\x89PNG\r\n\x1a\nrest"), kind("image/png"));
        assert_eq!(
            kind_of(b"<svg onload=alert(1)>"),
            kind("application/octet-stream")
        );
    }

    #[test]
    fn reads_image_sizes_from_headers() {
        assert_eq!(image_size(b"GIF89a\x40\x01\xf0\x00"), Some((320, 240)));
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\x80\0\0\x01\xe0";
        assert_eq!(image_size(png), Some((640, 480)));
        let extended = b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\0\0\0\0\x3f\x01\0\xef\0\0";
        assert_eq!(image_size(extended), Some((320, 240)));
        let lossless = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f\x3f\xc1\x3b\0";
        assert_eq!(image_size(lossless), Some((320, 240)));
        let lossy = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x40\x01\xf0\x00";
        assert_eq!(image_size(lossy), Some((320, 240)));
        let jpeg = b"\xff\xd8\xff\xe0\0\x04\0\0\xff\xc0\0\x11\x08\0\xf0\x01\x40";
        assert_eq!(image_size(jpeg), Some((320, 240)));
        assert_eq!(image_size(b"\xff\xd8\xff\xe0\xff\xff"), None);
        assert_eq!(image_size(b"plain"), None);
    }

    #[test]
    fn cleans_file_names() {
        assert_eq!(clean_file_name("C:\\Users\\me\\report.pdf"), "report.pdf");
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("..\n"), "file");
        assert_eq!(percent_encode("a b ü.txt"), "a%20b%20%C3%BC.txt");
    }
}
