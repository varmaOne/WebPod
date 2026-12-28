//! Decides how a website's icon should sit inside the macOS icon shape.
//!
//! Website icons come in three kinds, and each needs different treatment:
//!
//! - **full bleed**: an opaque square (a touch icon). It fills the shape.
//! - **tile**: a rounded square or similar with its own background and
//!   transparent corners. Its visible part is scaled to fill the shape, and the
//!   shape is painted with the tile's edge colour so the corners blend in.
//! - **glyph**: a logo on a transparent background. Stretching it to the edges
//!   crops it, so its visible part is centred on a plate with breathing room.

/// How to place the icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    FullBleed,
    Tile,
    Glyph,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub kind: Kind,
    /// The visible part of the image, as fractions of its size: `(x, y, width, height)`, origin top-left.
    pub bounds: (f64, f64, f64, f64),
    /// What to paint behind the image: the tile's edge colour, or a plate that contrasts with the glyph.
    pub background: [u8; 3],
    /// How much of the visible box is solid: about 0.79 for a disc, near 1 for a rounded square.
    pub coverage: f64,
    /// The image's most common vivid colour, for a tinted letter mark when the
    /// image is too small to show. `None` for images that are all greys.
    pub accent: Option<[u8; 3]>,
}

const VISIBLE: u8 = 24;
const OPAQUE: u8 = 232;
const LIGHT_PLATE: [u8; 3] = [255, 255, 255];
const DARK_PLATE: [u8; 3] = [28, 28, 30];

fn luminance(c: [u8; 3]) -> f64 {
    (0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2])) / 255.0
}

/// Hue bucket (0..12) for a vivid colour; `None` for greys, near-black and near-white.
fn hue_bucket(c: [u8; 3]) -> Option<usize> {
    let [r, g, b] = c.map(f64::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max < 50.0 || (max - min) / max < 0.3 {
        return None;
    }
    let d = max - min;
    let hue = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Some(((hue * 2.0) as usize).min(11))
}

/// Analyse `width` x `height` premultiplied RGBA pixels (as Core Graphics draws
/// them). `aspect` is the real image's width divided by its height (the pixels
/// may be a stretched thumbnail). `None` if nothing is visible.
pub fn analyze(rgba: &[u8], width: usize, height: usize, aspect: f64) -> Option<Fit> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    let pixel = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * width + x) * 4;
        let a = rgba[i + 3];
        // Undo premultiplication so colours can be averaged and compared.
        let c = |v: u8| if a == 0 { 0 } else { ((u32::from(v) * 255) / u32::from(a)).min(255) as u8 };
        [c(rgba[i]), c(rgba[i + 1]), c(rgba[i + 2]), a]
    };
    let solid = |x: usize, y: usize| pixel(x, y)[3] > OPAQUE;

    let (mut left, mut top, mut right, mut bottom) = (width, height, 0usize, 0usize);
    for y in 0..height {
        for x in 0..width {
            if pixel(x, y)[3] > VISIBLE {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    if left > right {
        return None;
    }
    let (box_width, box_height) = (right - left + 1, bottom - top + 1);

    // Within the visible box: how much is solid, how much of that is light, and the commonest vivid hue.
    let (mut opaque, mut light) = (0usize, 0usize);
    let mut hues = [(0usize, [0u64; 3]); 12];
    for y in top..=bottom {
        for x in left..=right {
            let p = pixel(x, y);
            if p[3] > OPAQUE {
                let rgb = [p[0], p[1], p[2]];
                opaque += 1;
                light += usize::from(luminance(rgb) > 0.82);
                if let Some(bucket) = hue_bucket(rgb) {
                    hues[bucket].0 += 1;
                    (0..3).for_each(|c| hues[bucket].1[c] += u64::from(rgb[c]));
                }
            }
        }
    }
    let average = |sum: [u64; 3], n: usize| [0, 1, 2].map(|c| (sum[c] / n.max(1) as u64) as u8);
    let accent = hues.iter().max_by_key(|h| h.0).filter(|h| h.0 * 20 >= opaque.max(1)).map(|h| average(h.1, h.0));
    let coverage = opaque as f64 / (box_width * box_height) as f64;
    let corners_opaque = [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)].iter().all(|&(x, y)| solid(x, y));

    // The colour just inside the outline of the visible shape, and whether it is one colour all round.
    let mut rim: Vec<[u8; 3]> = Vec::new();
    let inset = (box_width.min(box_height) / 24).max(1);
    let mut sample = |x: usize, y: usize| {
        if solid(x, y) {
            let p = pixel(x, y);
            rim.push([p[0], p[1], p[2]]);
        }
    };
    for y in top..=bottom {
        if let Some(x) = (left..=right).find(|&x| solid(x, y)) {
            sample((x + inset).min(right), y);
        }
        if let Some(x) = (left..=right).rev().find(|&x| solid(x, y)) {
            sample(x.saturating_sub(inset).max(left), y);
        }
    }
    for x in left..=right {
        if let Some(y) = (top..=bottom).find(|&y| solid(x, y)) {
            sample(x, (y + inset).min(bottom));
        }
        if let Some(y) = (top..=bottom).rev().find(|&y| solid(x, y)) {
            sample(x, y.saturating_sub(inset).max(top));
        }
    }
    let rim_sum = rim.iter().fold([0u64; 3], |mut sum, c| {
        (0..3).for_each(|i| sum[i] += u64::from(c[i]));
        sum
    });
    let rim_colour = average(rim_sum, rim.len());
    let near = |c: &[u8; 3]| (0..3).map(|i| (i32::from(c[i]) - i32::from(rim_colour[i])).abs()).sum::<i32>() <= 60;
    let rim_uniform = !rim.is_empty() && rim.iter().filter(|c| near(c)).count() * 100 >= rim.len() * 88;

    let shape_aspect = aspect * (box_width as f64 / width as f64) / (box_height as f64 / height as f64);
    let squarish = (0.9..=1.1).contains(&shape_aspect);

    let kind = if corners_opaque && coverage > 0.97 {
        Kind::FullBleed
    } else if squarish && rim_uniform && coverage > 0.70 {
        // A solid, roughly square shape in one colour at its edge: a rounded tile or a
        // disc with the logo inside. Its edge colour can extend to fill the icon shape.
        Kind::Tile
    } else {
        Kind::Glyph
    };

    let background = match kind {
        Kind::FullBleed | Kind::Tile => rim_colour,
        // An all-white logo would vanish on a white plate.
        Kind::Glyph if light * 100 >= opaque * 97 => DARK_PLATE,
        Kind::Glyph => LIGHT_PLATE,
    };

    let fraction = |v: usize, of: usize| v as f64 / of as f64;
    Some(Fit {
        kind,
        bounds: (fraction(left, width), fraction(top, height), fraction(box_width, width), fraction(box_height, height)),
        background,
        coverage,
        accent,
    })
}

/// Fit a `width` x `height` box, keeping its proportions, centred in a square of side `side`.
/// Returns `(x, y, width, height)` inside that square.
pub fn centered(width: f64, height: f64, side: f64) -> (f64, f64, f64, f64) {
    let scale = side / width.max(height).max(f64::MIN_POSITIVE);
    let (w, h) = (width * scale, height * scale);
    ((side - w) / 2.0, (side - h) / 2.0, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 64;

    /// A premultiplied RGBA image: `colour(x, y)` is a pixel's colour, or `None` for transparent.
    fn image(colour: impl Fn(usize, usize) -> Option<[u8; 3]>) -> Vec<u8> {
        let mut out = Vec::with_capacity(N * N * 4);
        for y in 0..N {
            for x in 0..N {
                match colour(x, y) {
                    Some([r, g, b]) => out.extend_from_slice(&[r, g, b, 255]),
                    None => out.extend_from_slice(&[0, 0, 0, 0]),
                }
            }
        }
        out
    }

    fn disc(x: usize, y: usize, cx: i32, cy: i32, r: i32) -> bool {
        (x as i32 - cx).pow(2) + (y as i32 - cy).pow(2) <= r * r
    }

    const GREEN: [u8; 3] = [37, 211, 102];
    const WHITE: [u8; 3] = [255, 255, 255];

    #[test]
    fn an_opaque_square_fills_the_shape() {
        let fit = analyze(&image(|_, _| Some([200, 30, 30])), N, N, 1.0).unwrap();
        assert_eq!(fit.kind, Kind::FullBleed);
        assert_eq!(fit.bounds, (0.0, 0.0, 1.0, 1.0));
    }

    #[test]
    fn a_white_disc_with_a_logo_inside_becomes_a_white_tile() {
        // What WhatsApp and Instagram serve: the logo on a white circle, corners transparent.
        let pixels = image(|x, y| {
            if disc(x, y, 32, 32, 9) {
                Some(GREEN)
            } else if disc(x, y, 32, 32, 28) {
                Some(WHITE)
            } else {
                None
            }
        });
        let fit = analyze(&pixels, N, N, 1.0).unwrap();
        assert_eq!(fit.kind, Kind::Tile);
        assert_eq!(fit.background, WHITE, "the white extends to fill the icon shape");
        assert_eq!(fit.accent, Some(GREEN));
        let (x, _, w, _) = fit.bounds;
        assert!((x - 4.0 / 64.0).abs() < 0.02 && (w - 57.0 / 64.0).abs() < 0.02, "{:?}", fit.bounds);
    }

    #[test]
    fn a_coloured_disc_becomes_a_tile_in_its_colour() {
        let pixels = image(|x, y| if disc(x, y, 40, 40, 16) { Some([88, 101, 242]) } else { None });
        let fit = analyze(&pixels, N, N, 1.0).unwrap();
        assert_eq!((fit.kind, fit.background), (Kind::Tile, [88, 101, 242]));
        assert!((0.72..0.82).contains(&fit.coverage), "a disc covers a little under 79% of its box: {}", fit.coverage);
    }

    #[test]
    fn an_open_logo_is_a_glyph_trimmed_to_what_is_visible() {
        // A plus sign: not solid enough to be a tile.
        let plus =
            |x: usize, y: usize| ((28..36).contains(&x) && (12..52).contains(&y)) || ((28..36).contains(&y) && (12..52).contains(&x));
        let fit = analyze(&image(|x, y| plus(x, y).then_some(GREEN)), N, N, 1.0).unwrap();
        assert_eq!((fit.kind, fit.background), (Kind::Glyph, LIGHT_PLATE));
        assert_eq!(fit.bounds, (12.0 / 64.0, 12.0 / 64.0, 40.0 / 64.0, 40.0 / 64.0));
        // The same logo in white needs a dark plate to be seen.
        assert_eq!(analyze(&image(|x, y| plus(x, y).then_some([250, 250, 250])), N, N, 1.0).unwrap().background, DARK_PLATE);
    }

    #[test]
    fn a_wide_solid_shape_is_not_stretched_into_a_tile() {
        // A red rounded bar, like a video-play button: solid, but far from square.
        let bar = |x: usize, y: usize| (6..58).contains(&x) && (20..44).contains(&y);
        assert_eq!(analyze(&image(|x, y| bar(x, y).then_some([255, 0, 0])), N, N, 1.0).unwrap().kind, Kind::Glyph);
        // A square thumbnail of a wide image is also wide in reality.
        assert_eq!(analyze(&image(|x, y| disc(x, y, 32, 32, 28).then_some(GREEN)), N, N, 2.0).unwrap().kind, Kind::Glyph);
    }

    #[test]
    fn a_two_tone_shape_is_not_a_tile() {
        // Solid and square, but its edge is two colours: there is no one colour to extend.
        let pixels = image(|x, y| disc(x, y, 32, 32, 28).then_some(if x < 32 { [255, 0, 0] } else { [0, 0, 255] }));
        assert_eq!(analyze(&pixels, N, N, 1.0).unwrap().kind, Kind::Glyph);
    }

    #[test]
    fn accent_is_the_commonest_vivid_colour_never_a_grey() {
        // Mostly red with some blue and a lot of white (a multicoloured favicon).
        let pixels = image(|x, y| {
            Some(if y < 16 {
                [234, 67, 53]
            } else if y < 24 {
                [66, 133, 244]
            } else if x < 2 {
                [10, 10, 10]
            } else {
                WHITE
            })
        });
        assert_eq!(analyze(&pixels, N, N, 1.0).unwrap().accent, Some([234, 67, 53]));
        assert_eq!(analyze(&image(|_, _| Some([120, 120, 120])), N, N, 1.0).unwrap().accent, None);
    }

    #[test]
    fn nothing_visible_or_bad_input_is_none() {
        assert_eq!(analyze(&image(|_, _| None), N, N, 1.0), None);
        assert_eq!(analyze(&[0; 8], N, N, 1.0), None);
        assert_eq!(analyze(&[], 0, 0, 1.0), None);
    }

    #[test]
    fn premultiplied_colour_is_recovered() {
        // Half-transparent red is stored premultiplied as (128, 0, 0, 128).
        let mut pixels = image(|x, _| (x < 32).then_some([255, 0, 0]));
        for y in 0..N {
            let i = (y * N + 40) * 4;
            pixels[i..i + 4].copy_from_slice(&[128, 0, 0, 128]);
        }
        assert_eq!(analyze(&pixels, N, N, 1.0).unwrap().accent, Some([255, 0, 0]));
    }

    #[test]
    fn centering_keeps_proportions() {
        assert_eq!(centered(200.0, 100.0, 100.0), (0.0, 25.0, 100.0, 50.0));
        assert_eq!(centered(50.0, 100.0, 100.0), (25.0, 0.0, 50.0, 100.0));
    }
}
