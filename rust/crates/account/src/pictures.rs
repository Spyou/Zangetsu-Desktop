//! A profile's own picture and cover: made small enough, and uploaded.

use std::io::Cursor;

use base::http::Http;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{
        gif::{GifDecoder, GifEncoder, Repeat},
        jpeg::JpegEncoder,
    },
    imageops::FilterType,
};
use serde_json::{Value, json};
use url::Url;

use crate::cloud::{self, Cloud, refused};

/// The app's own upload service, the same as in the mobile app.
pub const SERVICE: &str = "https://zangetsu-logs.log-intake.workers.dev";
const MOST_STILL: usize = 512 << 10;
const MOST_GIF: usize = 1 << 20;
const AVATAR_SIDE: u32 = 768;
const GIF_SIDE: u32 = 512;
const GIF_FRAMES: usize = 60;
const COVER: (u32, u32) = (1600, 900);
/// Bigger files are refused before reading them.
const MOST_INPUT: usize = 12 << 20;
const GIF_INPUT_SIDE: u32 = 2048;
const GIF_INPUT_FRAMES: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Avatar,
    Cover,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a picture that we can read, or far too big.
    Picture,
    Cloud(cloud::Error),
}

impl From<cloud::Error> for Error {
    fn from(error: cloud::Error) -> Self {
        Self::Cloud(error)
    }
}

/// The bytes to upload, and their type.
type Ready = (Vec<u8>, &'static str);

fn prepare(bytes: &[u8], kind: Use) -> Option<Ready> {
    if bytes.len() > MOST_INPUT {
        return None;
    }
    let format = image::guess_format(bytes).ok()?;
    match (kind, format) {
        (Use::Avatar, ImageFormat::Gif) => gif(bytes),
        (Use::Cover, ImageFormat::Gif) => None,
        _ => still(bytes, format, kind),
    }
}

fn still(bytes: &[u8], format: ImageFormat, kind: Use) -> Option<Ready> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turned);
    let (most_wide, most_high) = match kind {
        Use::Avatar => (AVATAR_SIDE, AVATAR_SIDE),
        Use::Cover => COVER,
    };
    let clear = kind == Use::Avatar
        && picture.color().has_alpha()
        && picture.to_rgba8().pixels().any(|pixel| pixel[3] < 255);
    for percent in [100, 85, 70, 55, 40, 28, 18, 10] {
        let (wide, high) = (most_wide * percent / 100, most_high * percent / 100);
        let smaller = if picture.width() > wide || picture.height() > high {
            picture.resize(wide, high, FilterType::CatmullRom)
        } else if percent == 100 {
            picture.clone()
        } else {
            continue;
        };
        if clear {
            let mut out = Cursor::new(Vec::new());
            smaller.write_to(&mut out, ImageFormat::Png).ok()?;
            if out.get_ref().len() <= MOST_STILL {
                return Some((out.into_inner(), "image/png"));
            }
            continue;
        }
        let smaller = smaller.to_rgb8();
        for quality in [92, 85, 75, 65] {
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(&smaller)
                .ok()?;
            if out.len() <= MOST_STILL {
                return Some((out, "image/jpeg"));
            }
        }
    }
    None
}

fn gif(bytes: &[u8]) -> Option<Ready> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
    let (wide, high) = decoder.dimensions();
    if wide.max(high) > GIF_INPUT_SIDE {
        return None;
    }
    let mut frames = Vec::new();
    // Small copies, because 240 big ones would need gigabytes.
    for frame in decoder.into_frames() {
        if frames.len() == GIF_INPUT_FRAMES {
            return None;
        }
        let frame = frame.ok()?;
        let time = frame.delay();
        let small = shrink(frame.into_buffer().into(), GIF_SIDE).into_rgba8();
        frames.push((small, time));
    }
    let most = frames.len().min(GIF_FRAMES);
    for side in [512, 400, 320, 256, 192, 128, 96, 64] {
        let mut out = Vec::new();
        {
            let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
            encoder.set_repeat(Repeat::Infinite).ok()?;
            for index in 0..most {
                // Leaves frames out evenly, and keeps the length.
                let part = index * frames.len() / most..(index + 1) * frames.len() / most;
                let time: u32 = frames[part.clone()]
                    .iter()
                    .map(|(_, time)| time.numer_denom_ms())
                    .map(|(time, part)| time / part.max(1))
                    .sum();
                let picture = shrink(frames[part.start].0.clone().into(), side).into_rgba8();
                let time = image::Delay::from_numer_denom_ms(time.max(10), 1);
                encoder
                    .encode_frame(Frame::from_parts(picture, 0, 0, time))
                    .ok()?;
            }
        }
        if most > 0 && out.len() <= MOST_GIF {
            return Some((out, "image/gif"));
        }
    }
    None
}

fn shrink(picture: DynamicImage, side: u32) -> DynamicImage {
    if picture.width().max(picture.height()) > side {
        picture.resize(side, side, FilterType::Triangle)
    } else {
        picture
    }
}

/// Gives the address to put into the profile.
pub fn upload(
    http: &Http,
    cloud: &Cloud<'_>,
    service: &str,
    bytes: &[u8],
    kind: Use,
) -> Result<String, Error> {
    let (bytes, mime) = prepare(bytes, kind).ok_or(Error::Picture)?;
    let token = cloud.token()?;
    let answer = http
        .send_bytes(
            "POST",
            &format!("{service}/v1/avatar-slot"),
            &[("Authorization", &format!("Bearer {token}"))],
            mime,
            bytes,
        )
        .map_err(cloud::said)?;
    let answer: Value = serde_json::from_slice(&answer).unwrap_or_default();
    let url = answer["url"].as_str().unwrap_or_default().trim();
    if !url.starts_with("https://") {
        return Err(refused("invalid_response").into());
    }
    Ok(url.into())
}

/// A picture from the GIF search isn't ours to delete.
fn is_ours(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url
                .host_str()
                .is_some_and(|host| host != "klipy.com" && !host.ends_with(".klipy.com"))
    })
}

/// For a picture that no profile uses any more.
pub fn delete(http: &Http, cloud: &Cloud<'_>, service: &str, url: &str) -> Result<(), Error> {
    if !is_ours(url) {
        return Ok(());
    }
    let token = cloud.token()?;
    http.send(
        "DELETE",
        &format!("{service}/v1/avatar-slot"),
        &[("Authorization", &format!("Bearer {token}"))],
        &json!({ "url": url }),
    )
    .map_err(cloud::said)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use image::{Delay, Rgba, RgbaImage};

    use super::*;
    use crate::cloud::fake::{Person, serve};

    /// Noise can't be packed well, so this is the worst case.
    fn noise(wide: u32, high: u32, alpha: u8) -> RgbaImage {
        let mut seed = 1_u32;
        RgbaImage::from_fn(wide, high, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [a, b, c, _] = seed.to_be_bytes();
            Rgba([a, b, c, alpha])
        })
    }

    fn png(picture: &RgbaImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn big_pictures_get_small_enough() {
        let bytes = png(&noise(1700, 1000, 255));
        for (kind, most) in [(Use::Avatar, (768, 768)), (Use::Cover, COVER)] {
            let (ready, mime) = prepare(&bytes, kind).unwrap();
            let picture = image::load_from_memory(&ready).unwrap();
            assert_eq!(mime, "image/jpeg");
            assert!(ready.len() <= MOST_STILL);
            assert!(picture.width() <= most.0 && picture.height() <= most.1);
        }
        let (ready, mime) = prepare(&png(&noise(900, 900, 128)), Use::Avatar).unwrap();
        assert_eq!(mime, "image/png");
        assert!(ready.len() <= MOST_STILL);
        assert_eq!(prepare(b"no picture", Use::Avatar), None);
    }

    #[test]
    fn a_long_gif_keeps_moving_and_its_length() {
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new_with_speed(&mut bytes, 30);
            for index in 0..120_u8 {
                let picture = RgbaImage::from_pixel(600, 300, Rgba([index * 2, 0, 90, 255]));
                let time = Delay::from_numer_denom_ms(50, 1);
                encoder
                    .encode_frame(Frame::from_parts(picture, 0, 0, time))
                    .unwrap();
            }
        }
        assert_eq!(prepare(&bytes, Use::Cover), None);
        let (ready, mime) = prepare(&bytes, Use::Avatar).unwrap();
        assert_eq!(mime, "image/gif");
        assert!(ready.len() <= MOST_GIF);
        let decoder = GifDecoder::new(Cursor::new(&ready)).unwrap();
        assert_eq!(decoder.dimensions(), (512, 256));
        let frames = decoder.into_frames().collect_frames().unwrap();
        let time: u32 = frames
            .iter()
            .map(|frame| frame.delay().numer_denom_ms().0)
            .sum();
        assert_eq!((frames.len(), time), (60, 6000));
    }

    #[test]
    fn uploads_with_the_login_and_deletes_only_our_own() {
        let http = Http::new("test");
        let person = Person::new("me");
        let url = serve(|request, headers, body| {
            assert_eq!(headers["authorization"], "Bearer token-me");
            match request {
                "POST /v1/avatar-slot" => {
                    assert_eq!(headers["content-type"], "image/jpeg");
                    (200, json!({ "url": "https://cdn/a.jpg" }))
                }
                "DELETE /v1/avatar-slot" => {
                    assert_eq!(body["url"], "https://cdn/a.jpg");
                    (200, json!({}))
                }
                other => panic!("{other}"),
            }
        });
        let cloud = Cloud::new(&http, &person, &url);
        let bytes = png(&noise(20, 20, 255));
        let sent = upload(&http, &cloud, &url, &bytes, Use::Avatar).unwrap();
        delete(&http, &cloud, &url, &sent).unwrap();
        for other in ["klipy:cat", "https://static.klipy.com/a.gif"] {
            delete(&http, &cloud, "http://127.0.0.1:9", other).unwrap();
        }
    }
}
