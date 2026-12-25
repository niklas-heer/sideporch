//! Recognises videos browsers can play, from their bytes: MP4, `QuickTime`
//! and `WebM`. Reads only the headers, so it works on a stored file without
//! loading it.
//!
//! A file counts as a video only if it holds a video track with a size.
//! That leaves out sound-only files and pictures that share the MP4
//! container (M4A, HEIC, AVIF), and gives the page the size to reserve.

use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Video {
    pub mime: &'static str,
    /// As shown, after any rotation the file asks for.
    pub width: u32,
    pub height: u32,
}

/// Boxes or elements looked at per level, so a crafted file can't keep the
/// server reading.
const MAX_ENTRIES: usize = 1024;

/// What kind of video `file` is, if it is one browsers can play.
pub fn identify(file: &mut (impl Read + Seek)) -> Option<Video> {
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let head: [u8; 8] = read_at(file, 0)?;
    if head.ends_with(b"ftyp") {
        mp4(file, size)
    } else if head.starts_with(&EBML) {
        webm(file, size)
    } else {
        None
    }
}

fn read_at<const N: usize>(file: &mut (impl Read + Seek), at: u64) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn u32_at(file: &mut (impl Read + Seek), at: u64) -> Option<u32> {
    read_at(file, at).map(u32::from_be_bytes)
}

/// Where a box's or element's contents are.
#[derive(Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
}

// MP4 and QuickTime: nested boxes, each a size and a four-letter type.

fn mp4(file: &mut (impl Read + Seek), size: u64) -> Option<Video> {
    let mime = match &read_at::<4>(file, 8)? {
        b"qt  " => "video/quicktime",
        // Sound, and camera raw files, in the same container.
        b"M4A " | b"M4B " | b"M4P " | b"crx " => return None,
        _ => "video/mp4",
    };
    let whole = Span {
        start: 0,
        end: size,
    };
    let movie = boxes(file, whole, *b"moov").into_iter().next()?;
    boxes(file, movie, *b"trak").into_iter().find_map(|track| {
        let (width, height) = track_size(file, track)?;
        Some(Video {
            mime,
            width,
            height,
        })
    })
}

/// The boxes of type `kind` directly inside `parent`.
fn boxes(file: &mut (impl Read + Seek), parent: Span, kind: [u8; 4]) -> Vec<Span> {
    let mut found = Vec::new();
    let mut at = parent.start;
    for _ in 0..MAX_ENTRIES {
        let Some((this, contents)) = read_box(file, at, parent.end) else {
            break;
        };
        if this == kind {
            found.push(contents);
        }
        at = contents.end;
    }
    found
}

fn read_box(file: &mut (impl Read + Seek), at: u64, limit: u64) -> Option<([u8; 4], Span)> {
    let size = u32_at(file, at)?;
    let kind = read_at(file, at.checked_add(4)?)?;
    let (header, size) = match size {
        // Up to the end of what holds it.
        0 => (8, limit.checked_sub(at)?),
        1 => (16, u64::from_be_bytes(read_at(file, at.checked_add(8)?)?)),
        size => (8, u64::from(size)),
    };
    let start = at.checked_add(header)?;
    let end = at.checked_add(size)?;
    (start <= end && end <= limit).then_some((kind, Span { start, end }))
}

/// The size a video track is shown at, or `None` for other tracks.
fn track_size(file: &mut (impl Read + Seek), track: Span) -> Option<(u32, u32)> {
    let media = boxes(file, track, *b"mdia").into_iter().next()?;
    let handler = boxes(file, media, *b"hdlr").into_iter().next()?;
    if &read_at::<4>(file, handler.start.checked_add(8)?)? != b"vide" {
        return None;
    }
    let header = boxes(file, track, *b"tkhd").into_iter().next()?;
    // Version 1 has 64-bit times, which move the rest by 12 bytes.
    let [version] = read_at(file, header.start)?;
    let matrix = header
        .start
        .checked_add(if version == 1 { 52 } else { 40 })?;
    let turned = u32_at(file, matrix)? == 0
        && u32_at(file, matrix.checked_add(16)?)? == 0
        && u32_at(file, matrix.checked_add(4)?)? != 0;
    // 16.16 fixed point.
    let width = u32_at(file, matrix.checked_add(36)?)? >> 16;
    let height = u32_at(file, matrix.checked_add(40)?)? >> 16;
    sized(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

fn sized((width, height): (u32, u32)) -> Option<(u32, u32)> {
    (width > 0 && height > 0).then_some((width, height))
}

// WebM: nested EBML elements, each an id and a length of variable size.

const EBML: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_ae6b;
const TRACK_ENTRY: u32 = 0xae;
const VIDEO: u32 = 0xe0;
const PIXEL_WIDTH: u32 = 0xb0;
const PIXEL_HEIGHT: u32 = 0xba;
const DISPLAY_WIDTH: u32 = 0x54b0;
const DISPLAY_HEIGHT: u32 = 0x54ba;
const DISPLAY_UNIT: u32 = 0x54b2;

fn webm(file: &mut (impl Read + Seek), size: u64) -> Option<Video> {
    let (_, header) = read_element(file, 0, size)?;
    // Matroska files that aren't WebM rarely play in browsers.
    let doc_type = element(file, header, DOC_TYPE)?;
    if &read_at::<4>(file, doc_type.start)? != b"webm" {
        return None;
    }
    let rest = Span {
        start: header.end,
        end: size,
    };
    let segment = element(file, rest, SEGMENT)?;
    let tracks = element(file, segment, TRACKS)?;
    let (width, height) = elements(file, tracks, TRACK_ENTRY)
        .into_iter()
        .find_map(|track| {
            let video = element(file, track, VIDEO)?;
            let pixels = sized((
                number(file, video, PIXEL_WIDTH)?,
                number(file, video, PIXEL_HEIGHT)?,
            ))?;
            // The display size is in pixels unless it names another unit.
            let display = (number(file, video, DISPLAY_UNIT).unwrap_or(0) == 0)
                .then(|| {
                    sized((
                        number(file, video, DISPLAY_WIDTH)?,
                        number(file, video, DISPLAY_HEIGHT)?,
                    ))
                })
                .flatten();
            Some(display.unwrap_or(pixels))
        })?;
    Some(Video {
        mime: "video/webm",
        width,
        height,
    })
}

fn element(file: &mut (impl Read + Seek), parent: Span, id: u32) -> Option<Span> {
    elements(file, parent, id).into_iter().next()
}

/// The elements with `id` directly inside `parent`.
fn elements(file: &mut (impl Read + Seek), parent: Span, id: u32) -> Vec<Span> {
    let mut found = Vec::new();
    let mut at = parent.start;
    for _ in 0..MAX_ENTRIES {
        let Some((this, contents)) = read_element(file, at, parent.end) else {
            break;
        };
        if this == id {
            found.push(contents);
        }
        at = contents.end;
    }
    found
}

fn read_element(file: &mut (impl Read + Seek), at: u64, limit: u64) -> Option<(u32, Span)> {
    let (id, id_length) = vint(file, at, true)?;
    let id = u32::try_from(id).ok()?;
    let size_at = at.checked_add(id_length)?;
    let (size, size_length) = vint(file, size_at, false)?;
    let start = size_at.checked_add(size_length)?;
    // Browsers that record video leave the length open: all bits set.
    let open = size == (1_u64 << (7_u64.checked_mul(size_length)?)).checked_sub(1)?;
    let end = if open {
        limit
    } else {
        start.checked_add(size)?
    };
    (start <= end && end <= limit).then_some((id, Span { start, end }))
}

/// A variable-length number and how many bytes it took: the zero bits
/// before the first one say how many bytes follow. Ids keep that marker bit.
fn vint(file: &mut (impl Read + Seek), at: u64, keep_marker: bool) -> Option<(u64, u64)> {
    let [first] = read_at(file, at)?;
    let extra = first.leading_zeros();
    if extra > 7 {
        return None;
    }
    let mut value = u64::from(first);
    if !keep_marker {
        value ^= 0x80_u64 >> extra;
    }
    for offset in 1..=u64::from(extra) {
        let [byte] = read_at(file, at.checked_add(offset)?)?;
        value = (value << 8) | u64::from(byte);
    }
    Some((value, u64::from(extra).checked_add(1)?))
}

/// An unsigned number element inside `parent`.
fn number(file: &mut (impl Read + Seek), parent: Span, id: u32) -> Option<u32> {
    let span = element(file, parent, id)?;
    let mut value = 0_u64;
    for at in span.start..span.end.min(span.start.saturating_add(8)) {
        let [byte] = read_at(file, at)?;
        value = (value << 8) | u64::from(byte);
    }
    u32::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn video(data: &[u8]) -> Option<Video> {
        identify(&mut Cursor::new(data))
    }

    fn atom(kind: [u8; 4], contents: &[u8]) -> Vec<u8> {
        let size = u32::try_from(contents.len().saturating_add(8)).unwrap();
        [&size.to_be_bytes()[..], &kind, contents].concat()
    }

    /// A track of `kind`, 640 by 360, turned by a quarter if `turned`.
    fn track(kind: [u8; 4], version: u8, turned: bool) -> Vec<u8> {
        let one = 0x0001_0000_u32;
        let (a, b, c, d) = if turned {
            (0, one, one.wrapping_neg(), 0)
        } else {
            (one, 0, 0, one)
        };
        let mut header = vec![version, 0, 0, 7];
        header.resize(if version == 1 { 52 } else { 40 }, 0);
        for value in [a, b, 0, c, d, 0, 0, 0, 0x4000_0000, 640 << 16, 360 << 16] {
            header.extend(value.to_be_bytes());
        }
        let handler = [&[0; 8][..], &kind, &[0; 13]].concat();
        let media = atom(*b"mdia", &atom(*b"hdlr", &handler));
        atom(*b"trak", &[atom(*b"tkhd", &header), media].concat())
    }

    fn movie(brand: [u8; 4], tracks: &[Vec<u8>]) -> Vec<u8> {
        let kind = [&brand[..], &[0, 0, 2, 0], b"isom"].concat();
        [
            atom(*b"ftyp", &kind),
            atom(*b"mdat", b"frames"),
            atom(*b"moov", &tracks.concat()),
        ]
        .concat()
    }

    fn size(data: &[u8]) -> Option<(&'static str, u32, u32)> {
        video(data).map(|video| (video.mime, video.width, video.height))
    }

    #[test]
    fn recognises_mp4_and_quicktime() {
        let sound = track(*b"soun", 0, false);
        let picture = track(*b"vide", 0, false);
        assert_eq!(
            size(&movie(*b"isom", &[sound.clone(), picture.clone()])),
            Some(("video/mp4", 640, 360))
        );
        assert_eq!(
            size(&movie(*b"qt  ", std::slice::from_ref(&picture))),
            Some(("video/quicktime", 640, 360))
        );
        // Phones film upright by turning the picture.
        assert_eq!(
            size(&movie(*b"isom", &[track(*b"vide", 0, true)])),
            Some(("video/mp4", 360, 640))
        );
        assert_eq!(
            size(&movie(*b"mp42", &[track(*b"vide", 1, false)])),
            Some(("video/mp4", 640, 360))
        );
        // Sound alone, sound with a cover, and a file without tracks.
        assert_eq!(video(&movie(*b"isom", &[sound])), None);
        assert_eq!(video(&movie(*b"M4A ", &[picture])), None);
        assert_eq!(video(&atom(*b"ftyp", b"heic\0\0\0\0mif1")), None);
    }

    fn ebml(id: &[u8], contents: &[u8]) -> Vec<u8> {
        let size = u8::try_from(contents.len()).unwrap();
        assert!(size < 127);
        [id, &[0x80 | size], contents].concat()
    }

    fn webm_file(doc_type: &[u8], display: bool, open: bool) -> Vec<u8> {
        let mut picture = [
            ebml(&[0xb0], &640_u16.to_be_bytes()),
            ebml(&[0xba], &360_u16.to_be_bytes()),
        ]
        .concat();
        if display {
            picture.extend(ebml(&[0x54, 0xb0], &480_u16.to_be_bytes()));
            picture.extend(ebml(&[0x54, 0xba], &360_u16.to_be_bytes()));
        }
        let sound = ebml(&[0xae], &ebml(&[0x83], &[2]));
        let picture = ebml(&[0xae], &ebml(&[0xe0], &picture));
        let tracks = ebml(&[0x16, 0x54, 0xae, 0x6b], &[sound, picture].concat());
        let header = ebml(&EBML, &ebml(&[0x42, 0x82], doc_type));
        let segment = if open {
            let id = [0x18, 0x53, 0x80, 0x67];
            [
                &id[..],
                &[0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
                &tracks,
            ]
            .concat()
        } else {
            ebml(&[0x18, 0x53, 0x80, 0x67], &tracks)
        };
        [header, segment].concat()
    }

    #[test]
    fn recognises_webm() {
        assert_eq!(
            size(&webm_file(b"webm", false, false)),
            Some(("video/webm", 640, 360))
        );
        // Browsers' own recordings leave the segment's length open.
        assert_eq!(
            size(&webm_file(b"webm", false, true)),
            Some(("video/webm", 640, 360))
        );
        assert_eq!(
            size(&webm_file(b"webm", true, false)),
            Some(("video/webm", 480, 360))
        );
        assert_eq!(video(&webm_file(b"matroska", false, false)), None);
    }

    #[test]
    fn survives_broken_and_hostile_files() {
        for file in [
            movie(*b"isom", &[track(*b"vide", 0, false)]),
            webm_file(b"webm", true, true),
        ] {
            // Cut short anywhere, it is a video or not, but never a panic.
            for end in 0..file.len() {
                let _ = video(&file[..end]);
            }
            for at in 0..file.len() {
                let mut broken = file.clone();
                broken[at] = 0xff;
                let _ = video(&broken);
                broken[at] = 0;
                let _ = video(&broken);
            }
        }
        // A page dressed up as a video stays what it is.
        assert_eq!(video(b"\0\0\0\x18ftypisom<script>alert(1)</script>"), None);
        assert_eq!(video(b"\x1a\x45\xdf\xa3<script>"), None);
        assert_eq!(video(b""), None);
    }
}
