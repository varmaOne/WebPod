//! Icon rendering: Pod app icons (from a website's icon or a letter mark) and
//! WebPod's own crab-in-a-pod mark. Everything is drawn on a 1024-point grid.

use crate::ui::ns;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSAffineTransform, NSData, NSDictionary, NSString};
use webpod_core::icns;
use webpod_core::icon_fit::{self, Fit, Kind};

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

fn rgb(hex: u32) -> Retained<NSColor> {
    let c = |shift: u32| ((hex >> shift) & 0xff) as f64 / 255.0;
    unsafe { NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), 1.0) }
}

/// Render `draw` (which paints on a 1024x1024 grid) into a `size`-pixel bitmap.
pub fn bitmap(size: u32, draw: &dyn Fn()) -> Retained<NSBitmapImageRep> {
    unsafe {
        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), size as isize, size as isize, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
        .expect("bitmap");
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).expect("graphics context");
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        context.setImageInterpolation(NSImageInterpolation::High);
        let scale = NSAffineTransform::transform();
        scale.scaleBy(size as f64 / 1024.0);
        scale.concat();
        draw();
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        rep
    }
}

pub fn png(rep: &NSBitmapImageRep) -> Vec<u8> {
    unsafe {
        let data: Option<Retained<NSData>> = rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new());
        data.map(|d| d.to_vec()).unwrap_or_default()
    }
}

/// An `.icns` with every size macOS wants.
pub fn icns(draw: &dyn Fn()) -> Vec<u8> {
    let images: Vec<_> = icns::SIZES.iter().map(|&size| (size, png(&bitmap(size, draw)))).collect();
    icns::encode(&images)
}

/// An NSImage of `points` size (rendered at 2x) for use in the UI.
pub fn image(points: f64, draw: &dyn Fn()) -> Retained<NSImage> {
    unsafe {
        let image = NSImage::initWithSize(NSImage::alloc(), CGSize::new(points, points));
        image.addRepresentation(&bitmap((points * 2.0) as u32, draw));
        image
    }
}

/// The standard macOS icon shape, with its soft drop shadow.
fn squircle() -> Retained<NSBezierPath> {
    unsafe { NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(100.0, 100.0, 824.0, 824.0), 186.0, 186.0) }
}

fn with_shadow(draw: impl FnOnce()) {
    unsafe {
        NSGraphicsContext::saveGraphicsState_class();
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.3)));
        shadow.setShadowOffset(CGSize::new(0.0, -10.0));
        shadow.setShadowBlurRadius(22.0);
        shadow.set();
        draw();
        NSGraphicsContext::restoreGraphicsState_class();
    }
}

fn gradient(top: u32, bottom: u32, path: &NSBezierPath) {
    unsafe {
        if let Some(gradient) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &rgb(bottom), &rgb(top)) {
            gradient.drawInBezierPath_angle(path, 90.0);
        }
    }
}

/// The squircle's box on the 1024 grid.
const SHAPE: (f64, f64) = (100.0, 824.0);
/// How much of the shape a logo on a plate occupies.
const GLYPH_SCALE: f64 = 0.62;
/// Below this many pixels a website icon is too coarse to show; it only tints the letter mark.
const MIN_PIXELS: isize = 48;
const ANALYSIS: usize = 96;
/// Tiles less solid than this are round rather than rounded squares.
const ROUND_BELOW: f64 = 0.86;
const DISC_ZOOM: f64 = 1.23;
const TILE_ZOOM: f64 = 1.04;

/// The largest pixel width `image` can be drawn at without blurring (vector images count as large).
pub fn pixel_width(image: &NSImage) -> isize {
    unsafe { image.representations().iter().map(|r| if r.pixelsWide() <= 0 { 1024 } else { r.pixelsWide() }).max().unwrap_or(0) }
}

/// Whether `image` has any real colour (some sites also offer a one-colour version of their icon).
pub fn is_colourful(image: &NSImage) -> bool {
    fit(image).is_some_and(|fit| fit.accent.is_some())
}

/// Work out how `image` should sit in the icon shape (see `webpod_core::icon_fit`).
fn fit(image: &NSImage) -> Option<Fit> {
    unsafe {
        let n = ANALYSIS as isize;
        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), n, n, 8, 4, true, false, NSDeviceRGBColorSpace, n * 4, 32,
        )?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        image.drawInRect_fromRect_operation_fraction(rect(0.0, 0.0, n as f64, n as f64), CGRect::ZERO, NSCompositingOperation::Copy, 1.0);
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        let data = rep.bitmapData();
        if data.is_null() {
            return None;
        }
        let size = image.size();
        let aspect = if size.height > 0.0 { size.width / size.height } else { 1.0 };
        icon_fit::analyze(std::slice::from_raw_parts(data, ANALYSIS * ANALYSIS * 4), ANALYSIS, ANALYSIS, aspect)
    }
}

fn letter_mark(shape: &NSBezierPath, name: &str, tint: Option<[u8; 3]>) {
    unsafe {
        match tint {
            // The website's own colour, a little darker at the bottom.
            Some([r, g, b]) => {
                let shade = |v: u8, by: f64| (f64::from(v) * by) as u32;
                let mix = |by: f64| (shade(r, by) << 16) | (shade(g, by) << 8) | shade(b, by);
                gradient(mix(1.0), mix(0.78), shape)
            }
            None => gradient(0xFF8A4C, 0xC8380B, shape),
        }
        let letter = name.trim().chars().next().unwrap_or('P').to_uppercase().to_string();
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_retained_objects(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[
                Retained::into_super(Retained::into_super(NSFont::systemFontOfSize_weight(470.0, NSFontWeightSemibold))),
                Retained::into_super(Retained::into_super(NSColor::whiteColor())),
            ],
        );
        let text = ns(&letter);
        let size = text.sizeWithAttributes(Some(&attrs));
        text.drawAtPoint_withAttributes(CGPoint::new(512.0 - size.width / 2.0, 512.0 - size.height / 2.0), Some(&attrs));
    }
}

/// Paint a Pod's app icon: the website's icon fitted to the macOS icon shape, or a letter mark.
pub fn draw_pod(source: Option<&NSImage>, name: &str) {
    let shape = squircle();
    let (origin, side) = SHAPE;
    let plan = source.and_then(|image| fit(image).map(|fit| (image, fit)));
    unsafe {
        with_shadow(|| {
            NSColor::whiteColor().setFill();
            shape.fill();
        });
        NSGraphicsContext::saveGraphicsState_class();
        shape.addClip();
        match plan {
            Some((image, fit)) if pixel_width(image) >= MIN_PIXELS => {
                let [r, g, b] = fit.background;
                rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).setFill();
                shape.fill();
                // The visible part of the image, in the image's own coordinates (its origin is bottom-left).
                let (size, (x, y, w, h)) = (image.size(), fit.bounds);
                let visible = rect(x * size.width, (1.0 - y - h) * size.height, w * size.width, h * size.height);
                let target = match fit.kind {
                    Kind::FullBleed => rect(origin, origin, side, side),
                    // Cover the shape, keeping proportions, enlarged just enough that the tile's own
                    // edge (often shaded) falls outside it: a disc must reach the shape's corners.
                    Kind::Tile => {
                        let zoom = if fit.coverage < ROUND_BELOW { DISC_ZOOM } else { TILE_ZOOM };
                        let scale = side * zoom / visible.size.width.min(visible.size.height);
                        let (w, h) = (visible.size.width * scale, visible.size.height * scale);
                        rect(512.0 - w / 2.0, 512.0 - h / 2.0, w, h)
                    }
                    Kind::Glyph => {
                        let inner = side * GLYPH_SCALE;
                        let (dx, dy, w, h) = icon_fit::centered(visible.size.width, visible.size.height, inner);
                        let inset = origin + (side - inner) / 2.0;
                        rect(inset + dx, inset + dy, w, h)
                    }
                };
                let from = if fit.kind == Kind::FullBleed { CGRect::ZERO } else { visible };
                image.drawInRect_fromRect_operation_fraction(target, from, NSCompositingOperation::SourceOver, 1.0);
            }
            // Too coarse to show: keep its colour for the letter mark.
            Some((_, fit)) => letter_mark(&shape, name, fit.accent),
            None => letter_mark(&shape, name, None),
        }
        NSGraphicsContext::restoreGraphicsState_class();
    }
}

fn oval(cx: f64, cy: f64, r: f64) -> Retained<NSBezierPath> {
    unsafe { NSBezierPath::bezierPathWithOvalInRect(rect(cx - r, cy - r, r * 2.0, r * 2.0)) }
}

fn line(from: (f64, f64), to: (f64, f64), width: f64) {
    unsafe {
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(CGPoint::new(from.0, from.1));
        path.lineToPoint(CGPoint::new(to.0, to.1));
        path.setLineWidth(width);
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.stroke();
    }
}

/// WebPod's mark: a crab whose shell is a pod holding three peas (one shell, many pods).
pub fn draw_logo() {
    let shape = squircle();
    let shell = rgb(0xFFF3E4);
    unsafe {
        with_shadow(|| {
            NSColor::whiteColor().setFill();
            shape.fill();
        });
        gradient(0xFF8A4C, 0xC2350A, &shape);
        shell.setFill();
        shell.setStroke();
        for side in [-1.0, 1.0] {
            let x = |dx: f64| 512.0 + side * dx;
            // Legs, arm and claw.
            line((x(170.0), 420.0), (x(300.0), 330.0), 34.0);
            line((x(215.0), 395.0), (x(335.0), 400.0), 34.0);
            line((x(240.0), 520.0), (x(318.0), 640.0), 44.0);
            // Claw: a disc with an open pincer pointing up and slightly inward.
            let mouth = 90.0 + side * 12.0;
            let claw = NSBezierPath::bezierPath();
            claw.moveToPoint(CGPoint::new(x(318.0), 690.0));
            claw.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(
                CGPoint::new(x(318.0), 690.0),
                86.0,
                mouth + 24.0,
                mouth + 336.0,
            );
            claw.closePath();
            claw.fill();
            // Eye stalk and eye.
            line((x(88.0), 600.0), (x(96.0), 700.0), 30.0);
            oval(x(98.0), 726.0, 50.0).fill();
        }
        rgb(0x3B1A0E).setFill();
        for side in [-1.0, 1.0] {
            oval(512.0 + side * 98.0, 730.0, 22.0).fill();
        }
        // The shell: a pod.
        shell.setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(232.0, 330.0, 560.0, 290.0), 145.0, 145.0).fill();
        rgb(0xE65A22).setFill();
        for dx in [-150.0, 0.0, 150.0] {
            oval(512.0 + dx, 475.0, 52.0).fill();
        }
    }
}

/// Render a Pod's icon from `source` (or a letter mark), keep a PNG for the
/// Hub's own UI, and return the `.icns` for the Pod's app bundle.
pub fn save(pod: &webpod_core::Pod, source: Option<&NSImage>) -> Vec<u8> {
    let draw = || draw_pod(source, &pod.name);
    let path = crate::state::paths().icon(&pod.id);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, png(&bitmap(512, &draw)));
    icns(&draw)
}

fn saved(pod: &webpod_core::Pod) -> Option<Retained<NSImage>> {
    let path = crate::state::paths().icon(&pod.id);
    unsafe { NSImage::initWithContentsOfFile(NSImage::alloc(), &ns(&path.to_string_lossy())) }
}

/// The `.icns` for a Pod whose icon was saved earlier (used when its app is regenerated).
pub fn icns_from_saved(pod: &webpod_core::Pod) -> Vec<u8> {
    match saved(pod) {
        Some(image) => icns(&|| unsafe {
            image.drawInRect_fromRect_operation_fraction(
                rect(0.0, 0.0, 1024.0, 1024.0),
                CGRect::ZERO,
                NSCompositingOperation::SourceOver,
                1.0,
            )
        }),
        None => save(pod, None),
    }
}

/// A Pod's icon for display in the Hub.
pub fn load(pod: &webpod_core::Pod) -> Retained<NSImage> {
    saved(pod).unwrap_or_else(|| image(64.0, &|| draw_pod(None, &pod.name)))
}
