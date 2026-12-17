//! Decode once per sheet, then bake each authored pose into premultiplied RGBA.

use std::io::Cursor;

use anyhow::{Context, Result, ensure};
use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, ColorType, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage, imageops};

use crate::Clip;

pub(super) fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

pub(super) fn decode(mut bytes: Vec<u8>, budget: &mut Limits) -> Result<Vec<Frame>> {
    // Some old GIF encoders wrote a second block terminator before the trailer.
    // Try the original first: the compressed payload can legitimately end in zero.
    let mut attempt = budget.clone();
    match decode_frames(&bytes, &mut attempt) {
        Err(_) if bytes.starts_with(b"GIF") && bytes.ends_with(&[0, 0, 0x3b]) => {
            bytes.remove(bytes.len() - 2);
            decode_frames(&bytes, budget)
        }
        result => {
            *budget = attempt;
            result
        }
    }
}

fn decode_frames(bytes: &[u8], budget: &mut Limits) -> Result<Vec<Frame>> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if reader.format() == Some(ImageFormat::Gif) {
        let mut decoder = GifDecoder::new(reader.into_inner())?;
        decoder.set_limits(budget.clone())?;
        let mut frames = Vec::new();
        for frame in decoder.into_frames() {
            let frame = frame?;
            budget.reserve_usize(frame.buffer().len())?;
            ensure!(frames.len() < 4096, "too many GIF frames");
            frames.push(frame);
        }
        ensure!(!frames.is_empty(), "GIF contains no frames");
        Ok(frames)
    } else {
        reader.limits(budget.clone());
        let image = reader.decode()?.into_rgba8();
        budget.reserve_usize(image.len())?;
        Ok(vec![Frame::new(image)])
    }
}

pub(super) struct Transform {
    pub crop: [u32; 4],
    pub offset: [u32; 2],
    pub magnification: u32,
    pub flip: bool,
    pub key: u32,
}

impl Transform {
    pub fn apply(&self, source: &RgbaImage, budget: &mut Limits) -> Result<RgbaImage> {
        let [x, y, w, h] = self.crop;
        let width = if w == 0 { source.width() } else { w };
        let height = if h == 0 { source.height() } else { h };
        ensure!(x < source.width() && y < source.height(), "crop misses the sheet");
        let [dx, dy] = self.offset;
        let factor = self.magnification;
        let out_w = width.saturating_add(dx).saturating_mul(factor);
        let out_h = height.saturating_add(dy).saturating_mul(factor);
        budget.reserve_buffer(out_w, out_h, ColorType::Rgba8)?;
        let [_, r, g, b] = self.key.to_be_bytes();
        // Each output pixel maps to exactly one source pixel. Offsets are outside the mirrored crop.
        Ok(RgbaImage::from_fn(out_w, out_h, |col, row| {
            let Some(u) = (col / factor).checked_sub(dx) else { return Rgba([0; 4]) };
            let Some(v) = (row / factor).checked_sub(dy) else { return Rgba([0; 4]) };
            let u = if self.flip { width - 1 - u } else { u };
            let Some(mut pixel) = source.get_pixel_checked(x + u, y + v).copied() else { return Rgba([0; 4]) };
            if self.key != 0 && pixel.0[..3] == [r, g, b] {
                return Rgba([0; 4]);
            } else if pixel[3] < 255 {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel.0[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
            pixel
        }))
    }
}

fn visible_bounds<'a>(images: impl Iterator<Item = &'a RgbaImage>) -> Option<[u32; 4]> {
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for image in images {
        for (x, y, pixel) in image.enumerate_pixels() {
            if pixel[3] != 0 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    (right > left && bottom > top).then_some([left, top, right, bottom])
}

// A looping character can offer a smaller pose. Always judge a one-shot
// effect at its peak so a small request never picks its last fading speck.
pub(super) fn thumbnail(clip: &Clip, edge: u32) -> Option<RgbaImage> {
    let mut best = None;
    let mut coverage = 0;
    for frame in &clip.frames {
        let image = frame.image.as_ref();
        let alpha = image.pixels().map(|p| u64::from(p[3])).sum::<u64>();
        if alpha <= coverage {
            continue;
        }
        let [x, y, right, bottom] = visible_bounds(std::iter::once(image))?;
        let (width, height) = (right - x, bottom - y);
        if width.max(height) <= edge {
            best = Some(imageops::crop_imm(image, x, y, width, height));
        } else if clip.once {
            best = None;
        } else {
            continue;
        }
        coverage = alpha;
    }
    best.map(|crop| crop.to_image())
}

// Trim once for the whole character. Trimming each frame separately makes feet slide.
pub(super) fn fit_canvas<'a>(clips: impl Iterator<Item = &'a mut Clip>, budget: &mut Limits) -> Result<()> {
    let frames: Vec<_> = clips.flat_map(|clip| &mut clip.frames).collect();
    let [left, top, right, bottom] = visible_bounds(frames.iter().map(|f| f.image.as_ref())).context("sprite has no visible pixels")?;
    let size = (right - left, bottom - top);
    for frame in frames {
        budget.reserve_buffer(size.0, size.1, ColorType::Rgba8)?;
        if frame.image.dimensions() != size || left != 0 || top != 0 {
            let mut canvas = RgbaImage::new(size.0, size.1);
            imageops::replace(&mut canvas, frame.image.as_ref(), -i64::from(left), -i64::from(top));
            frame.image = canvas.into();
        }
    }
    Ok(())
}
