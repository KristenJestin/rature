//! An animated gif or webp, decoded off the main thread into the frames GPUI plays. Given the
//! bytes of one, GPUI draws a webp's first frame only, and decodes every frame of a gif whatever
//! their number: they are decoded here instead, bounded in number, in pixels a frame and in
//! pixels all together, and refused past those bounds with why. GPUI is given the frames, never
//! the file's path. Read again unchanged while its frames are still held (a page read again after
//! another program wrote it), an animation gets those same frames back rather than being decoded
//! again: GPUI keeps drawing from what it already has of them.

use std::io::{self, Cursor, ErrorKind};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use gpui_kit::RenderImage;
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder as _, Delay, Frame, Frames, ImageDecoder as _, ImageFormat};

use crate::canvas_files::MOST_PIXELS as MOST_SIDE;

/// The most frames an animation has.
pub const MOST_FRAMES: usize = 1000;

/// The most pixels an animation's frames have, all together: each frame is decoded whole, four
/// bytes a pixel, and these take 256 MiB, as the largest still image does
/// ([`crate::canvas_files::MOST_PIXELS`] a side).
pub const MOST_PIXELS: u64 = MOST_SIDE as u64 * MOST_SIDE as u64;

/// A frame said to last this long or less, in ms, lasts [`SLOW`] instead, as in a browser: a gif
/// whose frames say 0 ms would have the window drawn again at each frame it can show.
const FASTEST: u32 = 10;
const SLOW: u32 = 100;

/// The frames of `bytes` as GPUI plays them, with their delays, when they are an animated gif or
/// webp; none for any other image, a gif of one frame or a webp that is not animated included,
/// which GPUI draws from their bytes. Refused when it is larger than [`MOST_SIDE`] a side, has
/// more than [`MOST_FRAMES`] frames or more than [`MOST_PIXELS`] pixels in all, and when a frame
/// cannot be decoded. At most one frame past those bounds is decoded, to know that it is there.
/// Decodes: call it off the main thread.
pub fn frames(bytes: &[u8]) -> io::Result<Option<Arc<RenderImage>>> {
    let format = match image::guess_format(bytes) {
        Ok(format @ (ImageFormat::Gif | ImageFormat::WebP)) => format,
        _ => return Ok(None),
    };
    if let Some(frames) = held(bytes) {
        return Ok(Some(frames));
    }
    let Some(decoded) = decode(bytes, format, MOST_FRAMES, MOST_PIXELS)? else {
        return Ok(None);
    };
    let frames = Arc::new(RenderImage::new(decoded));
    hold(bytes, &frames);
    Ok(Some(frames))
}

/// Refuses the gif or webp `bytes`, `width` by `height` as their header says, as [`frames`]
/// refuses them for their number of frames or their pixels in all, without decoding them: their
/// frames are counted from their blocks (a gif's image descriptors, an animated webp's `ANMF`
/// chunks), each as large as the whole image, as decoded. Any other image, a still one, passes;
/// so does a frame that [`frames`] could not decode, which this does not look into.
pub fn check(bytes: &[u8], (width, height): (u32, u32)) -> io::Result<()> {
    let count = match image::guess_format(bytes) {
        Ok(ImageFormat::Gif) => gif_frames(bytes, MOST_FRAMES),
        Ok(ImageFormat::WebP) => webp_frames(bytes, MOST_FRAMES),
        _ => return Ok(()),
    };
    // A still one is drawn by GPUI from its bytes.
    if count < 2 {
        return Ok(());
    }
    // [`bounded`] counts the pixels of the frames it decodes, up to the last it keeps.
    let frame = u64::from(width) * u64::from(height);
    if count.min(MOST_FRAMES) as u64 * frame > MOST_PIXELS {
        return Err(too_many_pixels(MOST_PIXELS));
    }
    if count > MOST_FRAMES {
        return Err(too_many_frames(MOST_FRAMES));
    }
    Ok(())
}

/// The frames of the gif `bytes`, counted up to one past `most`.
fn gif_frames(bytes: &[u8], most: usize) -> usize {
    gif_blocks(bytes, most).0
}

/// Whether the gif `bytes` end before its trailer: its file was cut short. Not looked for past
/// the most frames an animation has.
pub fn gif_is_cut(bytes: &[u8]) -> bool {
    gif_blocks(bytes, MOST_FRAMES).1
}

/// The frames of the gif `bytes`, counted up to one past `most`, and whether its bytes end before
/// its trailer: its image descriptors, the blocks between them skipped by their lengths, their
/// pixels never decompressed.
fn gif_blocks(bytes: &[u8], most: usize) -> (usize, bool) {
    // The colour table after a block whose flags are `packed`, when it has one.
    let table = |packed: u8| {
        if packed & 0x80 == 0 {
            0
        } else {
            3usize << ((packed & 0x07) + 1)
        }
    };
    // Where the sub-blocks starting at `at` end, past their empty one.
    let blocks = |mut at: usize| {
        while let Some(&length) = bytes.get(at) {
            at += 1 + usize::from(length);
            if length == 0 {
                break;
            }
        }
        at
    };
    // The signature, then the logical screen's descriptor, its flags last but two.
    let Some(&screen) = bytes.get(10) else {
        return (0, true);
    };
    let mut at = 13 + table(screen);
    let mut count = 0;
    while count <= most {
        match bytes.get(at) {
            // An extension: its label, then its sub-blocks.
            Some(0x21) => at = blocks(at + 2),
            // An image: its descriptor's nine bytes, its own colour table, the LZW code size,
            // then its data's sub-blocks.
            Some(0x2C) => {
                count += 1;
                let Some(&packed) = bytes.get(at + 9) else {
                    return (count, true);
                };
                at = blocks(at + 10 + table(packed) + 1);
            }
            None => return (count, true),
            // The trailer, or what is no block.
            _ => break,
        }
    }
    (count, false)
}

/// The frames of the webp `bytes`, counted up to one past `most`: its `ANMF` chunks, when its
/// `VP8X` chunk says it is animated; none when it is not, as it is then drawn still.
fn webp_frames(bytes: &[u8], most: usize) -> usize {
    // `RIFF`, its size, `WEBP`, then its chunks.
    let mut at = 12;
    let mut animated = false;
    let mut count = 0;
    while count <= most && at + 8 <= bytes.len() {
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        match &bytes[at..at + 4] {
            b"VP8X" => animated = bytes.get(at + 8).is_some_and(|flags| flags & 0x02 != 0),
            b"ANMF" => count += 1,
            _ => {}
        }
        at = at.saturating_add(8 + size + size % 2);
    }
    if animated { count } else { 0 }
}

/// The bytes `frames` take, decoded: what they count against the room of a page's images.
pub fn size(frames: &RenderImage) -> u64 {
    (0..frames.frame_count())
        .filter_map(|frame| frames.as_bytes(frame))
        .map(|bytes| bytes.len() as u64)
        .sum()
}

/// An animation decoded, by its file's bytes, for as long as something holds its frames.
struct Held {
    bytes: Box<[u8]>,
    frames: Weak<RenderImage>,
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

/// The frames of `bytes` decoded before, and still held.
fn held(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.retain(|held| held.frames.strong_count() > 0);
    held.iter()
        .find(|held| *held.bytes == *bytes)
        .and_then(|held| held.frames.upgrade())
}

fn hold(bytes: &[u8], frames: &Arc<RenderImage>) {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.retain(|held| held.frames.strong_count() > 0);
    held.push(Held {
        bytes: bytes.into(),
        frames: Arc::downgrade(frames),
    });
}

/// The frames of the gif or webp `bytes`, at most `most_frames` of them, holding at most
/// `most_pixels` pixels in all, in GPUI's colours (blue, green, red, alpha), with their delays;
/// none when it has only one, or is a webp that is not animated.
fn decode(
    bytes: &[u8],
    format: ImageFormat,
    most_frames: usize,
    most_pixels: u64,
) -> io::Result<Option<Vec<Frame>>> {
    let decoded = if format == ImageFormat::Gif {
        let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(image_error)?;
        bounded(
            decoder.dimensions(),
            decoder.into_frames(),
            most_frames,
            most_pixels,
        )?
    } else {
        let decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(image_error)?;
        if !decoder.has_animation() {
            return Ok(None);
        }
        bounded(
            decoder.dimensions(),
            decoder.into_frames(),
            most_frames,
            most_pixels,
        )?
    };
    Ok((decoded.len() > 1).then_some(decoded))
}

/// The `frames` of an animation `width` by `height`, decoded one after the other, and refused as
/// soon as one is past the bounds.
fn bounded(
    (width, height): (u32, u32),
    frames: Frames<'_>,
    most_frames: usize,
    most_pixels: u64,
) -> io::Result<Vec<Frame>> {
    if width == 0 || height == 0 {
        return Err(invalid("it has no size".into()));
    }
    if width > MOST_SIDE || height > MOST_SIDE {
        return Err(invalid(format!(
            "it is {width} by {height} pixels, larger than {MOST_SIDE} a side"
        )));
    }
    let mut kept = Vec::new();
    let mut pixels = 0u64;
    for frame in frames {
        if kept.len() == most_frames {
            return Err(too_many_frames(most_frames));
        }
        let frame = frame.map_err(image_error)?;
        let delay = lasting(frame.delay());
        let mut buffer = frame.into_buffer();
        let (across, down) = buffer.dimensions();
        pixels += u64::from(across) * u64::from(down);
        if pixels > most_pixels {
            return Err(too_many_pixels(most_pixels));
        }
        for pixel in buffer.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        kept.push(Frame::from_parts(buffer, 0, 0, delay));
    }
    Ok(kept)
}

/// How long a frame said to last `delay` is shown.
fn lasting(delay: Delay) -> Delay {
    let (numer, denom) = delay.numer_denom_ms();
    if u64::from(numer) <= u64::from(FASTEST) * u64::from(denom) {
        Delay::from_numer_denom_ms(SLOW, 1)
    } else {
        delay
    }
}

fn too_many_frames(most: usize) -> io::Error {
    invalid(format!("it has more than {most} frames"))
}

fn too_many_pixels(most: u64) -> io::Error {
    invalid(format!("its frames hold more than {most} pixels in all"))
}

fn invalid(error: String) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, error)
}

fn image_error(error: image::ImageError) -> io::Error {
    match error {
        image::ImageError::IoError(error) => error,
        other => invalid(other.to_string()),
    }
}

/// Animations made in memory for the tests: image writes a gif's frames, and a webp's still
/// frames only, which are put here in the chunks of an animation.
#[cfg(test)]
pub mod samples {
    use image::{Delay, Frame, Rgba, RgbaImage};

    pub const RED: [u8; 4] = [255, 0, 0, 255];
    pub const GREEN: [u8; 4] = [0, 255, 0, 255];
    pub const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// A gif `width` by `height`, a frame for each colour, shown the ms it says.
    pub fn gif(width: u32, height: u32, frames: &[([u8; 4], u32)]) -> Vec<u8> {
        let mut encoded = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut encoded);
            encoder
                .set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            encoder
                .encode_frames(frames.iter().map(|&(color, ms)| {
                    Frame::from_parts(
                        RgbaImage::from_pixel(width, height, Rgba(color)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(ms, 1),
                    )
                }))
                .unwrap();
        }
        encoded
    }

    /// A still lossless webp `width` by `height`, of one colour.
    pub fn still_webp(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let mut encoded = Vec::new();
        let pixels = RgbaImage::from_pixel(width, height, Rgba(color));
        image::codecs::webp::WebPEncoder::new_lossless(&mut encoded)
            .encode(
                pixels.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        encoded
    }

    /// An animated webp `width` by `height`, a frame for each colour, shown the ms it says, each
    /// drawn over the one before rather than blended with it.
    pub fn webp(width: u32, height: u32, frames: &[([u8; 4], u32)]) -> Vec<u8> {
        let mut chunks = Vec::new();
        // Alpha, and animation.
        let mut header = vec![0x12, 0, 0, 0];
        header.extend(u24(width - 1));
        header.extend(u24(height - 1));
        chunk(&mut chunks, b"VP8X", &header);
        // A background colour, and a loop count of 0: forever.
        chunk(&mut chunks, b"ANIM", &[0; 6]);
        for &(color, ms) in frames {
            let mut frame = [u24(0), u24(0), u24(width - 1), u24(height - 1), u24(ms)].concat();
            frame.push(0b10);
            frame.extend(vp8l(&still_webp(width, height, color)));
            chunk(&mut chunks, b"ANMF", &frame);
        }
        let mut riff = b"RIFF".to_vec();
        riff.extend(((chunks.len() + 4) as u32).to_le_bytes());
        riff.extend(b"WEBP");
        riff.extend(chunks);
        riff
    }

    fn u24(n: u32) -> [u8; 3] {
        let [a, b, c, _] = n.to_le_bytes();
        [a, b, c]
    }

    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        out.extend(name);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }

    /// The `VP8L` chunk of the still webp `still`, whole.
    fn vp8l(still: &[u8]) -> Vec<u8> {
        // `RIFF`, its size, `WEBP`, then its chunks.
        let mut at = 12;
        while at + 8 <= still.len() {
            let size = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
            let end = (at + 8 + size + size % 2).min(still.len());
            if &still[at..at + 4] == b"VP8L" {
                return still[at..end].to_vec();
            }
            at = end;
        }
        panic!("no VP8L chunk in the still webp")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::samples::*;
    use super::*;

    fn delays(frames: &RenderImage) -> Vec<Duration> {
        (0..frames.frame_count())
            .map(|frame| Duration::from(frames.delay(frame)))
            .collect()
    }

    fn ms(all: &[u64]) -> Vec<Duration> {
        all.iter().copied().map(Duration::from_millis).collect()
    }

    fn played(bytes: &[u8]) -> Arc<RenderImage> {
        frames(bytes).unwrap().expect("not played")
    }

    fn refused(bytes: &[u8]) -> String {
        match frames(bytes) {
            Err(error) => error.to_string(),
            Ok(frames) => panic!("not refused: {frames:?}"),
        }
    }

    #[test]
    fn an_animated_webp_plays_its_three_frames_with_their_delays() {
        let frames = played(&webp(3, 2, &[(RED, 100), (GREEN, 200), (BLUE, 300)]));
        assert_eq!(frames.frame_count(), 3);
        assert_eq!(delays(&frames), ms(&[100, 200, 300]));
        // Each whole, in GPUI's order: blue, green, red, alpha.
        for frame in 0..3 {
            assert_eq!(frames.as_bytes(frame).unwrap().len(), 3 * 2 * 4);
        }
        assert_eq!(frames.as_bytes(0).unwrap()[..4], [0, 0, 255, 255]);
        assert_eq!(frames.as_bytes(1).unwrap()[..4], [0, 255, 0, 255]);
        assert_eq!(frames.as_bytes(2).unwrap()[..4], [255, 0, 0, 255]);
        assert_eq!(size(&frames), 3 * 3 * 2 * 4);
    }

    #[test]
    fn an_animated_gif_plays_its_three_frames_with_their_delays() {
        let frames = played(&gif(3, 2, &[(RED, 100), (GREEN, 200), (BLUE, 300)]));
        assert_eq!(frames.frame_count(), 3);
        assert_eq!(delays(&frames), ms(&[100, 200, 300]));
        assert_eq!(frames.as_bytes(2).unwrap().len(), 3 * 2 * 4);
    }

    #[test]
    fn a_frame_said_to_last_10_ms_or_less_lasts_100() {
        let frames = played(&webp(2, 2, &[(RED, 0), (GREEN, 10), (BLUE, 20)]));
        assert_eq!(delays(&frames), ms(&[100, 100, 20]));
        let frames = played(&gif(2, 2, &[(RED, 0), (GREEN, 10), (BLUE, 20)]));
        assert_eq!(delays(&frames), ms(&[100, 100, 20]));
    }

    #[test]
    fn an_animation_past_the_most_frames_is_refused_with_its_reason() {
        let most = played(&gif(1, 1, &vec![(RED, 100); MOST_FRAMES]));
        assert_eq!(most.frame_count(), MOST_FRAMES);
        let why = refused(&gif(1, 1, &vec![(RED, 100); MOST_FRAMES + 1]));
        assert!(why.contains("more than 1000 frames"), "{why}");
        let why = refused(&webp(1, 1, &vec![(RED, 100); MOST_FRAMES + 1]));
        assert!(why.contains("more than 1000 frames"), "{why}");
    }

    #[test]
    fn an_animation_past_the_most_pixels_in_all_is_refused_with_its_reason() {
        // Three frames of 4 by 4: 48 pixels in all.
        for (format, bytes) in [
            (ImageFormat::Gif, gif(4, 4, &[(RED, 100); 3])),
            (ImageFormat::WebP, webp(4, 4, &[(RED, 100); 3])),
        ] {
            let kept = decode(&bytes, format, MOST_FRAMES, 48).unwrap().unwrap();
            assert_eq!(kept.len(), 3, "{format:?}");
            let Err(why) = decode(&bytes, format, MOST_FRAMES, 47) else {
                panic!("{format:?} not refused")
            };
            assert!(
                why.to_string().contains("more than 47 pixels in all"),
                "{format:?}: {why}"
            );
        }
    }

    #[test]
    fn an_animation_larger_than_8192_a_side_is_refused_with_its_reason() {
        let why = refused(&gif(MOST_SIDE + 1, 1, &[(RED, 100); 2]));
        assert!(why.contains("8193 by 1 pixels"), "{why}");
    }

    #[test]
    fn a_still_image_is_left_to_gpui() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba(RED))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        for still in [
            png,
            still_webp(2, 2, RED),
            gif(2, 2, &[(RED, 100)]),
            b"<svg/>".to_vec(),
        ] {
            assert!(frames(&still).unwrap().is_none());
        }
    }

    type Encode = fn(u32, u32, &[([u8; 4], u32)]) -> Vec<u8>;

    #[test]
    fn check_counts_the_frames_and_refuses_what_frames_refuses_without_decoding() {
        for (format, encode) in [("gif", gif as Encode), ("webp", webp as Encode)] {
            for count in [2, 3, MOST_FRAMES] {
                let bytes = encode(1, 1, &vec![(RED, 100); count]);
                let counted = if format == "gif" {
                    gif_frames(&bytes, MOST_FRAMES)
                } else {
                    webp_frames(&bytes, MOST_FRAMES)
                };
                assert_eq!(counted, count, "{format}");
            }
            let most = encode(1, 1, &vec![(RED, 100); MOST_FRAMES]);
            check(&most, (1, 1)).unwrap();
            let past = encode(1, 1, &vec![(RED, 100); MOST_FRAMES + 1]);
            let why = check(&past, (1, 1)).unwrap_err().to_string();
            assert!(why.contains("more than 1000 frames"), "{format}: {why}");
            assert_eq!(why, refused(&past), "{format}");
            // Each frame decoded as large as the whole image: its size, as its header says.
            let two = encode(1, 1, &[(RED, 100); 2]);
            check(&two, (MOST_SIDE, MOST_SIDE / 2)).unwrap();
            let why = check(&two, (MOST_SIDE, MOST_SIDE / 2 + 1))
                .unwrap_err()
                .to_string();
            assert!(why.contains("pixels in all"), "{format}: {why}");
        }
        // A still one, of any size, is GPUI's to draw.
        for still in [gif(1, 1, &[(RED, 100)]), still_webp(1, 1, RED)] {
            check(&still, (MOST_SIDE, MOST_SIDE)).unwrap();
        }
        assert_eq!(webp_frames(&still_webp(1, 1, RED), MOST_FRAMES), 0);
    }

    #[test]
    fn a_broken_animation_is_refused() {
        let mut cut = gif(8, 8, &[(RED, 100), (GREEN, 100), (BLUE, 100)]);
        cut.truncate(cut.len() / 2);
        let mut broken = b"GIF89a".to_vec();
        broken.extend([0xff; 32]);
        for bytes in [cut, broken] {
            assert!(frames(&bytes).is_err());
        }
    }

    #[test]
    fn an_animation_read_again_while_held_gets_the_same_frames() {
        // Its own colours: no other test holds these frames.
        let bytes = webp(5, 7, &[([1, 2, 3, 255], 70), ([4, 5, 6, 255], 90)]);
        let first = played(&bytes);
        assert!(Arc::ptr_eq(&first, &played(&bytes)));
        // Let go of, they are decoded again: GPUI is then told the old ones are gone.
        let id = first.id;
        drop(first);
        assert_ne!(played(&bytes).id, id);
    }
}
