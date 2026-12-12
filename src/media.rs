//! Files that are not text: pictures (PNG, JPEG, GIF, WebP, BMP, ICO),
//! PDF documents, and anything else that is not UTF-8.
//!
//! A picture is decoded here into RGBA pixels; a PDF is only looked into
//! (its pages and their sizes) — its pages are drawn when they are shown
//! (see `view::picture`). Any other binary file is shown as a hex dump, as
//! text. SVG files are text, opened as such; their picture is a preview
//! (see `svg_picture`).
//!
//! What is decided here is what the editor holds (`Binary`): such a
//! document is read-only and is never written back to its file.

use std::sync::{Arc, LazyLock};

use crate::editor::Encoding;

/// The most bytes of a binary file shown as hex. (16 a line: 65 536 lines.)
pub const HEX_LIMIT: usize = 1 << 20;

/// What a document that is not text holds.
#[derive(Clone)]
pub struct Binary {
    pub content: Content,
    /// The file's size, in bytes.
    pub size: u64,
    /// Changes whenever `content` does (another picture), so views know
    /// to show it anew.
    pub generation: u64,
    /// Something to say about it (an SVG with mistakes: what they are).
    pub note: Option<String>,
    /// A hash of the file's bytes, to tell when it changed.
    pub hash: u64,
}

#[derive(Clone)]
pub enum Content {
    Picture(Arc<Picture>),
    Pdf(Arc<PdfFile>),
    /// Shown as a hex dump (the document's text): the bytes shown.
    Hex {
        shown: usize,
    },
}

/// A decoded picture: straight (not premultiplied) RGBA, row by row.
pub struct Picture {
    /// What it was: "PNG", "JPEG", "SVG", …
    pub format: &'static str,
    /// Its own size (an SVG's as it says, which it may be drawn larger
    /// than): what 100% shows.
    pub size: (f32, f32),
    /// The pixels' size.
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A PDF document: its bytes, and the size of each page in points (as
/// shown, so a page turned sideways is wider than tall).
pub struct PdfFile {
    pub bytes: Arc<Vec<u8>>,
    pub pages: Vec<(f32, f32)>,
}

/// The kinds of file recognized by their first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Picture(image::ImageFormat),
    Pdf,
}

fn kind_of(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(b"%PDF-") {
        return Some(Kind::Pdf);
    }
    use image::ImageFormat as F;
    let format = match bytes {
        [0x89, b'P', b'N', b'G', ..] => F::Png,
        [0xFF, 0xD8, 0xFF, ..] => F::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => F::Gif,
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => F::WebP,
        [b'B', b'M', ..] => F::Bmp,
        [0, 0, 1, 0, ..] => F::Ico,
        _ => return None,
    };
    Some(Kind::Picture(format))
}

/// What a file is, read: text (in the encoding it is in: see
/// `Encoding::decode`), or something else, with the document's text for it
/// (a hex dump, or nothing).
pub enum Opened {
    Text(Encoding, String),
    Binary(String, Binary),
}

/// Read `bytes` (a file's): a picture or a PDF (known by their first
/// bytes, whatever else they would pass for), text, or else bytes shown
/// as hex. A picture or PDF that cannot be decoded is shown as hex, with
/// a note saying why.
pub fn open(bytes: &[u8]) -> Opened {
    let kind = kind_of(bytes);
    if kind.is_none()
        && let Some((encoding, text)) = Encoding::decode(bytes)
    {
        return Opened::Text(encoding, text);
    }
    let size = bytes.len() as u64;
    let binary = |content, note| Binary {
        content,
        size,
        generation: crate::editor::next_generation(),
        note,
        hash: hash_of(bytes),
    };
    let failed = match kind {
        Some(Kind::Picture(format)) => match decode_picture(bytes, format) {
            Ok(picture) => {
                return Opened::Binary(String::new(), binary(Content::Picture(picture), None));
            }
            Err(why) => why,
        },
        Some(Kind::Pdf) => match open_pdf(bytes) {
            Ok(pdf) => return Opened::Binary(String::new(), binary(Content::Pdf(pdf), None)),
            Err(why) => why,
        },
        None => String::new(),
    };
    let shown = bytes.len().min(HEX_LIMIT);
    let note = (!failed.is_empty()).then_some(failed);
    Opened::Binary(
        hex_dump(&bytes[..shown]),
        binary(Content::Hex { shown }, note),
    )
}

/// A hash of a file's `bytes`.
pub fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn decode_picture(bytes: &[u8], format: image::ImageFormat) -> Result<Arc<Picture>, String> {
    let image = image::load_from_memory_with_format(bytes, format)
        .map_err(|err| format!("cannot show this picture: {err}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Ok(Arc::new(Picture {
        format: format_name(format),
        size: (width as f32, height as f32),
        width,
        height,
        rgba: image.into_raw(),
    }))
}

fn format_name(format: image::ImageFormat) -> &'static str {
    use image::ImageFormat as F;
    match format {
        F::Png => "PNG",
        F::Jpeg => "JPEG",
        F::Gif => "GIF",
        F::WebP => "WebP",
        F::Bmp => "BMP",
        F::Ico => "ICO",
        _ => "picture",
    }
}

fn open_pdf(bytes: &[u8]) -> Result<Arc<PdfFile>, String> {
    let bytes = Arc::new(bytes.to_vec());
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.clone())
        .map_err(|err| format!("cannot show this PDF: {err}"))?;
    let pages: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
    if pages.is_empty() {
        return Err("cannot show this PDF: it has no pages".to_string());
    }
    Ok(Arc::new(PdfFile { bytes, pages }))
}

/// The most pixels an SVG is drawn with, across.
const SVG_MAX: f32 = 4096.0;

/// The fonts an SVG's text is set in: the system's, looked up once.
static FONTS: LazyLock<resvg::usvg::FontdbResolver> =
    LazyLock::new(resvg::usvg::FontdbResolver::system);

/// Draw SVG `text` into a picture: at its own size, at least `at_least`
/// pixels across (so a small icon is not blurry when it is shown large),
/// at most `SVG_MAX`.
pub fn svg_picture(text: &str, at_least: f32) -> Result<Arc<Picture>, String> {
    use resvg::{tiny_skia, usvg};
    let resolvers = usvg::Resolvers {
        font: &*FONTS,
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(text, &usvg::Options::default(), &resolvers)
        .map_err(|err| format!("SVG: {err}"))?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    let longest = w.max(h);
    let scale = (at_least / w).max(1.0).min(SVG_MAX / longest);
    let (pw, ph) = (
        (w * scale).ceil().max(1.0) as u32,
        (h * scale).ceil().max(1.0) as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).ok_or("SVG: nothing to draw")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia's pixels are premultiplied.
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let p = p.demultiply();
            [p.red(), p.green(), p.blue(), p.alpha()]
        })
        .collect();
    Ok(Arc::new(Picture {
        format: "SVG",
        size: (w, h),
        width: pw,
        height: ph,
        rgba,
    }))
}

/// `bytes` as lines of 16: the offset, the bytes in hex (in two groups of
/// eight), and the printable ones as characters.
pub fn hex_dump(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() / 16 * 78 + 78);
    for (row, chunk) in bytes.chunks(16).enumerate() {
        let _ = write!(out, "{:08x}  ", row * 16);
        for i in 0..16 {
            match chunk.get(i) {
                Some(b) => {
                    let _ = write!(out, "{b:02x} ");
                }
                None => out.push_str("   "),
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push(' ');
        out.push('|');
        out.extend(chunk.iter().map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        }));
        out.push_str("|\n");
    }
    out.pop(); // (no empty last line)
    out
}

/// A size in bytes as people say it: "512 bytes", "2.4 KB", "13 MB".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64;
    let mut unit = "";
    for name in UNITS {
        value /= 1000.0;
        unit = name;
        if value < 1000.0 {
            break;
        }
    }
    if value < 10.0 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_text(bytes: &[u8]) -> bool {
        matches!(open(bytes), Opened::Text(..))
    }

    fn binary_of(bytes: &[u8]) -> (String, Binary) {
        match open(bytes) {
            Opened::Binary(text, binary) => (text, binary),
            Opened::Text(..) => panic!("taken for text"),
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([255, 0, 0, 128]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn text_is_not_binary() {
        assert!(is_text(b"hello\n"));
        assert!(is_text("grüezi\n".as_bytes()));
        assert!(is_text(b""));
    }

    #[test]
    fn a_picture_is_decoded() {
        let (text, binary) = binary_of(&png(3, 2));
        assert!(text.is_empty());
        let Content::Picture(picture) = binary.content else {
            panic!("not a picture");
        };
        assert_eq!(
            (picture.format, picture.width, picture.height),
            ("PNG", 3, 2)
        );
        assert_eq!(&picture.rgba[..4], &[255, 0, 0, 128]);
    }

    #[test]
    fn a_broken_picture_is_shown_as_hex_and_says_why() {
        let mut bytes = png(3, 2);
        bytes.truncate(20);
        let (text, binary) = binary_of(&bytes);
        assert!(text.starts_with("00000000  89 50 4e 47"));
        assert!(matches!(binary.content, Content::Hex { shown: 20 }));
        assert!(binary.note.unwrap().contains("cannot show this picture"));
    }

    #[test]
    fn other_bytes_are_a_hex_dump() {
        let bytes: Vec<u8> = (0..20).chain([b'A', b'z', 0xff]).collect();
        let (text, binary) = binary_of(&bytes);
        assert_eq!(
            text,
            "00000000  00 01 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f  |................|\n\
             00000010  10 11 12 13 41 7a ff                              |....Az.|"
        );
        assert!(matches!(binary.content, Content::Hex { shown: 23 }));
        assert_eq!(binary.size, 23);
    }

    #[test]
    fn utf8_with_nul_bytes_is_binary() {
        assert!(!is_text(b"abc\0def"));
        assert!(is_text(b"abc def"));
        // Not UTF-8, but no zero bytes: older Windows text.
        assert!(is_text(&[b'c', b'a', b'f', 0xE9]));
    }

    #[test]
    fn a_pdf_that_is_not_one_is_shown_as_hex() {
        let (_, binary) = binary_of(b"%PDF-1.7\nnot really\0");
        assert!(matches!(binary.content, Content::Hex { .. }));
        assert!(binary.note.unwrap().contains("PDF"));
    }

    #[test]
    fn an_svg_is_drawn_at_least_as_large_as_asked() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5">
            <rect width="10" height="5" fill="#00ff00"/></svg>"##;
        let picture = svg_picture(svg, 100.0).unwrap();
        assert_eq!((picture.width, picture.height), (100, 50));
        assert_eq!(&picture.rgba[..4], &[0, 255, 0, 255]);
        assert!(svg_picture("<svg", 100.0).is_err());
    }

    #[test]
    fn sizes_are_said_as_people_say_them() {
        assert_eq!(human_size(512), "512 bytes");
        assert_eq!(human_size(2_400), "2.4 KB");
        assert_eq!(human_size(13_000_000), "13 MB");
    }
}
