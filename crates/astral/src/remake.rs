//! Makes every picture again from what it shows. A photo can carry where it was taken,
//! and a file can carry anything at all.

use std::io::Cursor;
use std::num::NonZeroU64;

use gif::{ColorOutput, DecodeOptions, Encoder, MemoryLimit};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};

const MOST_DOTS: u64 = 50_000_000;
// All its frames together.
const MOST_MOVING_DOTS: u64 = 400_000_000;
const MOST_MEMORY: u64 = 256 * 1024 * 1024;
const JPEG_QUALITY: u8 = 90;
// Real ones are far smaller.
const MOST_COLOURS: usize = 512 * 1024;

const CANT_OPEN: &str = "That picture can't be opened. It has to be a PNG, JPEG, GIF or WebP.";
const TOO_MANY_DOTS: &str = "That picture is too big. Make it smaller first.";

pub struct Made {
    pub bytes: Vec<u8>,
    /// What its name ends with.
    pub ends: &'static str,
    /// In dots.
    pub wide: u32,
    pub high: u32,
}

/// Which part of a picture shows, the way the old client keeps it: `x` and `y` say where,
/// from 0 to 100, and `scale` how much closer than the whole width or height.
pub struct Cut {
    /// How high it is for its width.
    pub shape: f64,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

impl Cut {
    /// Whether it's the middle of the whole, as every picture shows by itself.
    pub fn is_plain(&self) -> bool {
        (self.x, self.y, self.scale) == (50.0, 50.0, 1.0)
    }

    fn of(&self, picture: &DynamicImage) -> DynamicImage {
        let (wide, high) = (f64::from(picture.width()), f64::from(picture.height()));
        let scale = self.scale.max(1.0);
        let whole = wide.min(high / self.shape);
        let place = |all: f64, shows: f64, at: f64| {
            let at = at.clamp(0.0, 100.0) / 100.0;
            // First it fills the frame, then it comes closer.
            let from = (all - shows) * at + shows * (1.0 - 1.0 / scale) * at;
            (from.round() as u32, (shows / scale).round().max(1.0) as u32)
        };
        let (left, wide) = place(wide, whole, self.x);
        let (top, high) = place(high, whole * self.shape, self.y);
        picture.crop_imm(left, top, wide, high)
    }
}

/// Fits it in a square of `most` and a file of `largest`, or says what's wrong with it.
pub fn remake(given: &[u8], most: u32, largest: usize) -> Result<Made, String> {
    remake_part(given, None, most, largest)
}

/// The same with only a part of it. One that moves stays whole.
pub fn remake_part(
    given: &[u8],
    cut: Option<Cut>,
    most: u32,
    largest: usize,
) -> Result<Made, String> {
    let reader = ImageReader::new(Cursor::new(given)).with_guessed_format();
    let reader = reader.map_err(|_| CANT_OPEN)?;
    match reader.format() {
        Some(ImageFormat::Gif) => moving(given, most, largest),
        Some(ImageFormat::Jpeg) => still(reader, cut, most, largest, true),
        Some(ImageFormat::Png | ImageFormat::WebP) => still(reader, cut, most, largest, false),
        _ => Err(CANT_OPEN.to_string()),
    }
}

fn still(
    mut reader: ImageReader<Cursor<&[u8]>>,
    cut: Option<Cut>,
    mut most: u32,
    largest: usize,
    photo: bool,
) -> Result<Made, String> {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| CANT_OPEN)?;
    let (wide, high) = decoder.dimensions();
    if u64::from(wide) * u64::from(high) > MOST_DOTS {
        return Err(TOO_MANY_DOTS.to_string());
    }
    // How a phone was held, and what its colours mean, would be lost with the rest.
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let colours = decoder.icc_profile().ok().flatten();
    let colours = colours
        .filter(|colours| colours.len() <= MOST_COLOURS && colours.get(16..20) == Some(b"RGB "));

    let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| CANT_OPEN)?;
    picture.apply_orientation(turned);
    if let Some(cut) = cut {
        picture = cut.of(&picture);
    }
    if picture.width() > most || picture.height() > most {
        picture = picture.resize(most, most, FilterType::Lanczos3);
    }
    let mut picture = match !photo && picture.color().has_alpha() {
        true => DynamicImage::from(picture.into_rgba8()),
        false => DynamicImage::from(picture.into_rgb8()),
    };
    let ends = if photo { "jpg" } else { "png" };
    loop {
        let mut bytes = Vec::new();
        let colours = colours.clone();
        let made = match photo {
            true => written(
                JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY),
                &picture,
                colours,
            ),
            false => written(PngEncoder::new(&mut bytes), &picture, colours),
        };
        made.map_err(|_| CANT_OPEN)?;
        if bytes.len() <= largest {
            let (wide, high) = (picture.width(), picture.height());
            return Ok(Made {
                bytes,
                ends,
                wide,
                high,
            });
        }
        // Fine detail hardly packs, so it can only be made smaller.
        most = most.min(picture.width().max(picture.height())) * 3 / 4;
        if most == 0 {
            return Err(TOO_MANY_DOTS.to_string());
        }
        picture = picture.resize(most, most, FilterType::Lanczos3);
    }
}

fn written(
    mut encoder: impl ImageEncoder,
    picture: &DynamicImage,
    colours: Option<Vec<u8>>,
) -> image::ImageResult<()> {
    if let Some(colours) = colours {
        // Without them it still shows, only a little off.
        let _ = encoder.set_icc_profile(colours);
    }
    picture.write_with_encoder(encoder)
}

/// Every frame as it was, and nothing else that was in there.
fn moving(given: &[u8], most: u32, largest: usize) -> Result<Made, String> {
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::Indexed);
    // One byte a dot, and no frame is bigger than the whole may be.
    if let Some(memory) = NonZeroU64::new(u64::from(most) * u64::from(most)) {
        options.set_memory_limit(MemoryLimit::Bytes(memory));
    }
    let mut frames = options.read_info(given).map_err(|_| CANT_OPEN)?;
    let (wide, high) = (frames.width(), frames.height());
    if u32::from(wide.max(high)) > most {
        return Err(format!(
            "A GIF can be {most} dots wide and {most} high at most. That one is {wide} by {high}."
        ));
    }
    let palette = frames.global_palette().unwrap_or_default().to_vec();
    let mut bytes = Vec::new();
    let made = Encoder::new(&mut bytes, wide, high, &palette);
    let mut made = made.map_err(|_| CANT_OPEN)?;
    made.set_repeat(frames.repeat()).map_err(|_| CANT_OPEN)?;
    let mut dots = 0;
    while let Some(frame) = frames.read_next_frame().map_err(|_| CANT_OPEN)? {
        dots += u64::from(frame.width) * u64::from(frame.height);
        if dots > MOST_MOVING_DOTS {
            return Err(TOO_MANY_DOTS.to_string());
        }
        made.write_frame(frame).map_err(|_| CANT_OPEN)?;
    }
    if dots == 0 {
        return Err(CANT_OPEN.to_string());
    }
    drop(made);
    if bytes.len() > largest {
        return Err(TOO_MANY_DOTS.to_string());
    }
    Ok(Made {
        bytes,
        ends: "gif",
        wide: wide.into(),
        high: high.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn a_part_is_what_the_old_client_showed() {
        // As wide as three squares: red, green and blue.
        let picture = RgbaImage::from_fn(30, 10, |x, _| {
            let mut dot = [0, 0, 0, 255];
            dot[x as usize / 10] = 255;
            dot.into()
        });
        let mut given = Vec::new();
        let picture = DynamicImage::from(picture);
        let png = PngEncoder::new(&mut given);
        picture.write_with_encoder(png).unwrap();
        let part = |x, y, scale, shape| {
            let cut = Cut { shape, x, y, scale };
            let made = remake_part(&given, Some(cut), 1024, 20_000).unwrap();
            let shown = image::load_from_memory(&made.bytes).unwrap().into_rgb8();
            (made.wide, made.high, shown.get_pixel(0, 0).0)
        };

        assert_eq!(part(0.0, 50.0, 1.0, 1.0), (10, 10, [255, 0, 0]));
        assert_eq!(part(100.0, 50.0, 1.0, 1.0), (10, 10, [0, 0, 255]));
        assert_eq!(part(50.0, 0.0, 2.0, 1.0), (5, 5, [0, 255, 0]));
        assert_eq!(part(100.0, 100.0, 1.0, 1.0 / 3.0), (30, 10, [255, 0, 0]));
        assert_eq!(part(100.0, 50.0, 3.0, 1.0 / 3.0), (10, 3, [0, 0, 255]));
        let plain = |scale| Cut {
            shape: 1.0,
            x: 50.0,
            y: 50.0,
            scale,
        };
        assert!(plain(1.0).is_plain() && !plain(1.5).is_plain());
    }

    #[test]
    fn one_that_hardly_packs_is_made_smaller() {
        let mut last = 1u32;
        let noise = RgbaImage::from_fn(96, 48, |_, _| {
            last = last.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba(last.to_be_bytes())
        });
        let mut given = Vec::new();
        let png = PngEncoder::new(&mut given);
        DynamicImage::from(noise).write_with_encoder(png).unwrap();

        let made = remake(&given, 1024, 20_000).unwrap();
        assert_eq!(image::load_from_memory(&made.bytes).unwrap().width(), 96);
        let made = remake(&given, 1024, 9_000).unwrap();
        assert!(made.bytes.len() <= 9_000);
        let small = image::load_from_memory(&made.bytes).unwrap();
        assert_eq!(small.width(), small.height() * 2);
        assert!(remake(&given, 1024, 10).is_err());
    }
}
