//! Portrait (2:3) thumbnails cut from a wide video frame, for poster-shaped
//! cards when there's no real poster. A plain centre crop keeps the middle
//! third of the frame and often cuts the subject in half; this looks for the
//! most interesting window instead, in the spirit of smartcrop.js: detail
//! (edges), skin tones and colour, with a slight preference for the centre.
//! Black bars (letterboxing) are left out first.

use std::path::Path;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{GenericImageView, RgbImage};

/// Size of the saved portrait.
pub const WIDTH: u32 = 400;
pub const HEIGHT: u32 = 600;
/// Width the frame is analysed at (detail beyond this doesn't change the
/// choice).
const ANALYSIS_WIDTH: u32 = 240;
const SKIN: [f32; 3] = [0.78, 0.57, 0.44];

/// Crop `frame` to 2:3 around its most interesting part and save it as a
/// JPEG at `output`.
pub fn make_portrait(frame: &Path, output: &Path) -> Result<()> {
    let img = image::open(frame)
        .with_context(|| format!("reading {}", frame.display()))?
        .to_rgb8();
    let (top, bottom) = content_rows(&img);
    let h = bottom - top;
    let w = (h * 2 / 3).min(img.width());
    let x = best_window(&img, top, bottom, w);
    let crop = img.view(x, top, w, h).to_image();
    let out = image::imageops::resize(&crop, WIDTH, HEIGHT, FilterType::Lanczos3);
    let tmp = output.with_extension("part");
    {
        let file = std::fs::File::create(&tmp)?;
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(file, 85);
        enc.encode_image(&out)?;
    }
    std::fs::rename(&tmp, output)?;
    Ok(())
}

fn luma(p: &image::Rgb<u8>) -> f32 {
    (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0
}

/// Rows `[top, bottom)` without black bars at the top and bottom.
fn content_rows(img: &RgbImage) -> (u32, u32) {
    let (w, h) = img.dimensions();
    let dark = |y: u32| {
        let step = (w / 64).max(1);
        let (sum, n) = (0..w)
            .step_by(step as usize)
            .fold((0.0, 0), |(s, n), x| (s + luma(img.get_pixel(x, y)), n + 1));
        sum / (n as f32) < 0.04
    };
    let mut top = 0;
    while top < h / 3 && dark(top) {
        top += 1;
    }
    let mut bottom = h;
    while bottom > h - h / 3 && dark(bottom - 1) {
        bottom -= 1;
    }
    // Bars that deep are a dark scene, not letterboxing: keep it all.
    if top >= h / 3 || bottom <= h - h / 3 {
        (0, h)
    } else {
        (top, bottom)
    }
}

/// How interesting each column of the (content) area is.
fn column_scores(img: &RgbImage) -> Vec<f32> {
    let (w, h) = img.dimensions();
    let skin_norm = {
        let m = SKIN.iter().map(|c| c * c).sum::<f32>().sqrt();
        SKIN.map(|c| c / m)
    };
    // Saliency: how far a pixel's colour is from the picture's average (the
    // idea of frequency-tuned saliency). Subjects stand out from their
    // background even when a colour grade hides their skin tones; grass,
    // rocks and sky look like the rest of the frame.
    let n = (w * h) as f32;
    let mean = img.pixels().fold([0.0f32; 3], |m, p| {
        [m[0] + p[0] as f32, m[1] + p[1] as f32, m[2] + p[2] as f32]
    });
    let mean = mean.map(|c| c / n / 255.0);
    let distance = |p: &image::Rgb<u8>| {
        let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
        ((r - mean[0]).powi(2) + (g - mean[1]).powi(2) + (b - mean[2]).powi(2)).sqrt()
    };
    let max_distance = img.pixels().map(distance).fold(0.0f32, f32::max).max(1e-3);

    let mut cols = vec![0.0f32; w as usize];
    for y in 1..h {
        // Faces and subjects sit in the upper middle more than at the edges.
        let fy = y as f32 / h as f32;
        let row_weight = if (0.1..0.8).contains(&fy) { 1.0 } else { 0.5 };
        for x in 1..w {
            let p = img.get_pixel(x, y);
            let l = luma(p);
            let edge = (l - luma(img.get_pixel(x - 1, y))).abs()
                + (l - luma(img.get_pixel(x, y - 1))).abs();
            let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
            let mag = (r * r + g * g + b * b).sqrt();
            let skin = if mag > 0.0 && (0.15..0.95).contains(&l) {
                let d = ((r / mag - skin_norm[0]).powi(2)
                    + (g / mag - skin_norm[1]).powi(2)
                    + (b / mag - skin_norm[2]).powi(2))
                .sqrt();
                (1.0 - d / 0.12).max(0.0)
            } else {
                0.0
            };
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
            let sat = if (0.1..0.9).contains(&l) { sat } else { 0.0 };
            // People matter most; fine detail (grass, leaves, bikes) is
            // everywhere and mustn't outweigh them.
            let salient = distance(p) / max_distance;
            cols[x as usize] += row_weight * (salient * 2.0 + skin * 3.0 + edge * 0.4 + sat * 0.1);
        }
    }
    cols
}

/// Left edge (in `img` pixels) of the best `w`-wide window over rows
/// `[top, bottom)`.
fn best_window(img: &RgbImage, top: u32, bottom: u32, w: u32) -> u32 {
    let full_w = img.width();
    if w >= full_w {
        return 0;
    }
    // Analyse a small copy.
    let scale = ANALYSIS_WIDTH as f32 / full_w as f32;
    let small_h = (((bottom - top) as f32 * scale).round() as u32).max(1);
    let area = img.view(0, top, full_w, bottom - top).to_image();
    let small = image::imageops::resize(&area, ANALYSIS_WIDTH, small_h, FilterType::Triangle);
    let cols = column_scores(&small);
    let win = ((w as f32 * scale).round() as usize).clamp(1, cols.len());

    let mut prefix = vec![0.0f32; cols.len() + 1];
    for (i, c) in cols.iter().enumerate() {
        prefix[i + 1] = prefix[i] + c;
    }
    let total = prefix[cols.len()];
    let span = (cols.len() - win) as f32;
    if total < 1e-3 {
        // Nothing stands out (a flat picture): the centre.
        return (((span / 2.0).round() / scale).round() as u32).min(full_w - w);
    }
    let (mut best, mut best_score) = (0usize, f32::MIN);
    for x0 in 0..=cols.len() - win {
        let interest = (prefix[x0 + win] - prefix[x0]) / total;
        // Ties (a flat picture) go to the centre.
        let off_centre = if span > 0.0 {
            ((x0 as f32 - span / 2.0) / (span / 2.0)).abs()
        } else {
            0.0
        };
        let score = interest * (1.0 - 0.3 * off_centre);
        if score > best_score {
            (best, best_score) = (x0, score);
        }
    }
    ((best as f32 / scale).round() as u32).min(full_w - w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A dark 1600×900 frame with a detailed, skin-toned "subject" at
    /// `subject_x` (left edge, 200 px wide).
    fn frame(subject_x: u32, bars: u32) -> RgbImage {
        RgbImage::from_fn(1600, 900, |x, y| {
            if y < bars || y >= 900 - bars {
                return Rgb([0, 0, 0]);
            }
            if (subject_x..subject_x + 200).contains(&x) && (250..650).contains(&y) {
                // Skin with texture.
                let t = if (x / 4 + y / 4) % 2 == 0 { 0 } else { 30 };
                Rgb([200 - t, 145 - t, 112 - t])
            } else {
                Rgb([40, 45, 50])
            }
        })
    }

    #[test]
    fn finds_the_subject() {
        for subject_x in [100, 700, 1250] {
            let img = frame(subject_x, 0);
            let w = 600;
            let x = best_window(&img, 0, 900, w);
            assert!(
                x <= subject_x && x + w >= subject_x + 200,
                "subject at {subject_x} not inside window {x}..{}",
                x + w
            );
        }
    }

    #[test]
    fn flat_frames_crop_the_centre() {
        let img = RgbImage::from_pixel(1600, 900, Rgb([90, 90, 90]));
        assert_eq!(best_window(&img, 0, 900, 600), 500);
    }

    #[test]
    fn skips_letterbox_bars() {
        let img = frame(700, 120);
        assert_eq!(content_rows(&img), (120, 780));
        // A very dark scene isn't mistaken for bars.
        let night = RgbImage::from_pixel(1600, 900, Rgb([3, 3, 3]));
        assert_eq!(content_rows(&night), (0, 900));
    }

    /// Tuning aid: `PORTRAIT_TUNE=<dir> cargo test -p library tune -- --ignored`
    /// crops every `<n>.jpg` in `<dir>` to `<dir>/tune/<n>.jpg`.
    #[test]
    #[ignore]
    fn tune() {
        let dir = std::path::PathBuf::from(std::env::var("PORTRAIT_TUNE").unwrap());
        let out = dir.join("tune");
        std::fs::create_dir_all(&out).unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".jpg") && name.split('.').count() == 2 {
                make_portrait(&e.path(), &out.join(&name)).unwrap();
            }
        }
    }

    #[test]
    fn writes_a_portrait() {
        let dir = std::env::temp_dir().join(format!("rh-portrait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("frame.jpg");
        frame(1250, 100).save(&src).unwrap();
        let out = dir.join("p.jpg");
        make_portrait(&src, &out).unwrap();
        let p = image::open(&out).unwrap();
        assert_eq!((p.width(), p.height()), (WIDTH, HEIGHT));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
