//! What the bytes of a file that should be an image are, so that one that is not drawn is said to
//! be what it is: an SVG, or no image at all; a png, a jpeg, a gif or a webp whose end is missing.
//! Told from the blocks a file is made of, never decoded, and never from its name: each look goes
//! through the bytes once, whatever they hold.

use image::ImageFormat;

use crate::animation;

/// Whether `bytes` are meant to be an SVG, one that does not parse included: after what may come
/// before it (a byte order mark, an XML declaration, comments), their document type or their
/// first element is `svg`.
pub fn is_svg(bytes: &[u8]) -> bool {
    let plain: Vec<u8>;
    let mut rest = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => rest,
        // UTF-16, whose markup is ASCII with a zero beside each letter.
        [0xFF, 0xFE, rest @ ..] | [0xFE, 0xFF, rest @ ..] => {
            plain = rest.iter().copied().filter(|&byte| byte != 0).collect();
            plain.as_slice()
        }
        _ => bytes,
    };
    loop {
        rest = rest.trim_ascii_start();
        let past = if let Some(comment) = rest.strip_prefix(b"<!--") {
            after(comment, b"-->")
        } else if let Some(instruction) = rest.strip_prefix(b"<?") {
            after(instruction, b"?>")
        } else {
            break;
        };
        match past {
            Some(past) => rest = past,
            None => return false,
        }
    }
    let doctype = rest.strip_prefix(b"<!DOCTYPE");
    let Some(root) = doctype
        .map(<[u8]>::trim_ascii_start)
        .or_else(|| rest.strip_prefix(b"<"))
    else {
        return false;
    };
    let ends = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/' | b'[');
    let name = &root[..root.iter().position(ends).unwrap_or(root.len())];
    name == b"svg" || name.ends_with(b":svg")
}

/// What follows the first `end` in `text`.
fn after<'a>(text: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let at = text.windows(end.len()).position(|part| part == end)?;
    Some(&text[at + end.len()..])
}

/// The kind of image `bytes` are, when they end before it does: a png, a jpeg, a gif or a webp
/// whose file was cut short. None for a whole one, and for anything else. What comes after a
/// png's pixels may be missing: they are all there to be drawn. A jpeg is cut short only before
/// its pixels: cameras write some without an end marker, which are drawn whole, and nothing but
/// decoding them tells those from one cut among its pixels.
pub fn cut_short(bytes: &[u8]) -> Option<&'static str> {
    let (kind, whole) = match image::guess_format(bytes) {
        Ok(ImageFormat::Png) => ("PNG", png_is_whole(bytes)),
        Ok(ImageFormat::Jpeg) => ("JPEG", jpeg_is_whole(bytes)),
        Ok(ImageFormat::Gif) => ("GIF", !animation::gif_is_cut(bytes)),
        Ok(ImageFormat::WebP) => ("WebP", webp_is_whole(bytes)),
        _ => return None,
    };
    (!whole).then_some(kind)
}

/// The first `N` bytes from `at` on, when they are there.
fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk::<N>().copied()
}

/// Whether another chunk follows those of the png's pixels (`IDAT`).
fn png_is_whole(bytes: &[u8]) -> bool {
    // The signature, then the chunks: a length, a name, the data, a checksum.
    let mut at = 8;
    let mut pixels = false;
    while let Some([a, b, c, d, name @ ..]) = bytes_at::<8>(bytes, at) {
        let more = name == *b"IDAT";
        if pixels && !more {
            return true;
        }
        pixels = more;
        at = at.saturating_add(12 + u32::from_be_bytes([a, b, c, d]) as usize);
    }
    false
}

/// Whether the jpeg's pixels are at least begun. The segments before them are skipped by their
/// lengths: a thumbnail in one has pixels of its own.
fn jpeg_is_whole(bytes: &[u8]) -> bool {
    let mut at = 2;
    loop {
        let rest = bytes.get(at..).unwrap_or_default();
        let Some(marked) = rest.iter().position(|&byte| byte == 0xFF) else {
            return false;
        };
        // Any number of 0xFF may come before the marker's own byte.
        let Some(filled) = rest[marked..].iter().position(|&byte| byte != 0xFF) else {
            return false;
        };
        let marker = rest[marked + filled];
        at += marked + filled + 1;
        match marker {
            // The pixels, after a header of their own.
            0xDA => {
                let Some(length) = bytes_at::<2>(bytes, at) else {
                    return false;
                };
                return at + usize::from(u16::from_be_bytes(length)) < bytes.len();
            }
            // An end with no pixels: the decoder says what is wrong.
            0xD9 => return true,
            // Markers with no length.
            0x00 | 0x01 | 0xD0..=0xD8 => {}
            _ => match bytes_at::<2>(bytes, at) {
                Some(length) => at += usize::from(u16::from_be_bytes(length)),
                None => return false,
            },
        }
    }
}

/// Whether the webp is as long as its header says, its last byte of padding left out or not.
fn webp_is_whole(bytes: &[u8]) -> bool {
    bytes_at::<4>(bytes, 4)
        .is_some_and(|size| bytes.len() + 1 >= 8 + u32::from_le_bytes(size) as usize)
}

/// Images for the tests, and the same cut short.
#[cfg(test)]
pub mod samples {
    use std::io::Cursor;

    use image::{ImageFormat, Rgb, RgbImage};

    use crate::animation::samples::{BLUE, RED, gif, still_webp};

    /// An SVG that does not parse: its rectangle is not closed.
    pub const BROKEN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><rect width="9" height="9"></svg>"#;

    /// A whole image of each kind, by its name in a message and its extension.
    pub fn whole() -> [(&'static str, &'static str, Vec<u8>); 4] {
        let pixels = RgbImage::from_fn(32, 32, |x, y| {
            Rgb([(x * 7) as u8, (y * 5) as u8, (x * y) as u8])
        });
        let encoded = |format: ImageFormat| {
            let mut bytes = Vec::new();
            pixels
                .write_to(&mut Cursor::new(&mut bytes), format)
                .unwrap();
            bytes
        };
        [
            ("PNG", "png", encoded(ImageFormat::Png)),
            ("JPEG", "jpg", encoded(ImageFormat::Jpeg)),
            ("GIF", "gif", gif(8, 8, &[(RED, 100), (BLUE, 100)])),
            ("WebP", "webp", still_webp(32, 32, RED)),
        ]
    }

    /// The images of [`whole`], their second half missing; the jpeg cut in its tables, before its
    /// pixels.
    pub fn cut() -> [(&'static str, &'static str, Vec<u8>); 4] {
        whole().map(|(kind, extension, mut bytes)| {
            bytes.truncate(match kind {
                "JPEG" => 200,
                _ => bytes.len() / 2,
            });
            (kind, extension, bytes)
        })
    }

    /// A jpeg that lacks only its end marker.
    pub fn endless_jpeg() -> Vec<u8> {
        let [_, (_, _, mut bytes), ..] = whole();
        assert!(bytes.ends_with(&[0xFF, 0xD9]));
        bytes.truncate(bytes.len() - 2);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_cut_short_wherever_its_file_ends_before_its_pixels_do() {
        for (kind, _, bytes) in samples::whole() {
            let all = bytes.len();
            // The shortest file that is drawn whole.
            let enough = match kind {
                // The name of the chunk after the pixels, but neither its data nor its checksum.
                "PNG" => all - 4,
                "WebP" => all - 1,
                // The first byte of the pixels, after the marker and their header.
                "JPEG" => {
                    let mut pairs = bytes.windows(2);
                    let scan = pairs.position(|pair| pair == [0xFF, 0xDA]).unwrap();
                    scan + 2 + usize::from(bytes[scan + 3]) + 1
                }
                _ => all,
            };
            // Shorter than 12 bytes, a webp is not known as one.
            for length in 12..enough {
                let cut = cut_short(&bytes[..length]);
                assert_eq!(cut, Some(kind), "{length} of {all}");
            }
            for length in enough..=all {
                assert_eq!(cut_short(&bytes[..length]), None, "{kind}: {length}");
            }
            // What follows its end is no matter.
            let longer = [bytes, vec![0; 9]].concat();
            assert_eq!(cut_short(&longer), None, "{kind}");
        }
    }

    #[test]
    fn a_jpeg_that_lacks_only_its_end_marker_is_not_cut_short() {
        assert_eq!(cut_short(&samples::endless_jpeg()), None);
    }

    #[test]
    fn a_jpegs_thumbnail_does_not_stand_for_its_pixels() {
        let [_, (_, _, mut bytes), ..] = samples::whole();
        // An APP1 segment of 8 bytes, its length counted, holding pixels of its own.
        bytes.splice(2..2, [0xFF, 0xE1, 0, 8, 0xFF, 0xDA, 0, 2, 1, 1]);
        assert_eq!(cut_short(&bytes), None);
        bytes.truncate(200);
        assert_eq!(cut_short(&bytes), Some("JPEG"));
    }

    #[test]
    fn bytes_that_lie_about_their_lengths_are_looked_at_without_a_panic() {
        let heads: [&[u8]; 4] = [
            b"\x89PNG\r\n\x1a\n",
            b"\xff\xd8\xff",
            b"GIF89a",
            b"RIFF\xff\xff\xff\xffWEBP",
        ];
        for head in heads {
            for filler in [0x00, 0x21, 0x2C, 0x7F, 0xE1, 0xFF] {
                for length in 0..64 {
                    let bytes = [head, &vec![filler; length]].concat();
                    cut_short(&bytes);
                    is_svg(&bytes);
                }
            }
        }
    }

    #[test]
    fn an_svg_is_known_by_its_first_element_or_its_document_type() {
        let utf_16: Vec<u8> = "\u{feff}<?xml version=\"1.0\"?><svg/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let svgs: [&[u8]; 9] = [
            b"<svg",
            b"<svg/>",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect></svg>",
            b"\xef\xbb\xbf\n <svg>",
            b"<?xml version=\"1.0\"?>\n<!-- a <b> --><!-- c -->\n<svg>",
            b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"svg11.dtd\"><svg>",
            b"<!DOCTYPE svg[<!ENTITY a \"b\">]><svg>",
            b"<s:svg xmlns:s=\"http://www.w3.org/2000/svg\">",
            &utf_16,
        ];
        for svg in svgs {
            assert!(is_svg(svg), "{}", String::from_utf8_lossy(svg));
        }
        let others: [&[u8]; 9] = [
            b"",
            b"  \n",
            b"# Notes\n\nAn `<svg>` is an image.\n",
            b"<!DOCTYPE html><html><svg></svg></html>",
            b"<html><svg></svg></html>",
            b"<svgs>",
            b"<!-- <svg>",
            b"<",
            b"\xff\xfe",
        ];
        for other in others {
            assert!(!is_svg(other), "{}", String::from_utf8_lossy(other));
        }
    }
}
