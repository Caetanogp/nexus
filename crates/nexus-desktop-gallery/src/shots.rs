//! `--shots DIR`: every story drawn to a PNG file, light and dark, with no window and no display. GPUI's headless
//! context lays the stories out with the real text system and fonts, and its headless renderer draws them: wgpu on
//! Linux (Mesa's lavapipe on a machine with no GPU), Metal on macOS.
//!
//! The clock is GPUI's test clock, so a shot is the same on every run: the first frame starts each animation, the
//! clock moves on [`SETTLE`], and the next frame is the shot. Every one-shot motion has ended by then; a loop is at
//! the same point each time.
//!
//! Hover, pressed and focused cells (`sheet::Probe`) need input. For each one, the runner moves the pointer to the
//! piece's middle, presses it or clicks it and presses a key, draws a frame, and pastes that piece from it into the
//! shot. One picture shows every state side by side.
//!
//! `--diff BEFORE AFTER`: the stories whose pixels changed, with a picture of each change.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use image::{Rgba, RgbaImage};
use nexus_desktop_ui::assets::Assets;

use crate::sheet::{Probe, Probed};
use crate::stage::Stage;
use crate::stories::STORIES;

type Fallible<T> = Result<T, Box<dyn Error>>;

/// The headless window: as wide as the gallery's stage, tall enough for the longest story.
const WIDTH: f32 = 1000.;
const HEIGHT: f32 = 2000.;
/// How long the clock moves on before a shot: past the slowest one-shot motion (`motion::SLOW`, a spin-in).
const SETTLE: Duration = Duration::from_secs(3);
/// How long a probe waits before its frame: a hover's fade ends, and no tooltip shows yet (`motion::TOOLTIP_DELAY`).
const PROBE_SETTLE: Duration = Duration::from_millis(400);
/// What a probe pastes around its piece, in logical pixels: room for a focus ring or a shadow.
const PROBE_MARGIN: f32 = 6.;

/// Draw each story, or only those in `only`, to `dir`.
pub fn run(dir: &Path, only: &[String]) -> Fallible<()> {
    std::fs::create_dir_all(dir)?;
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut app = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(false, cx);
    });
    let window: AnyWindowHandle = app
        .open_window(size(px(WIDTH), px(HEIGHT)), |_, cx| cx.new(|_| Stage::new(0, false)))?
        .into();
    let mut names = Vec::new();
    for (ix, story) in STORIES.iter().enumerate() {
        if !only.is_empty() && !only.iter().any(|name| name == story.name) {
            continue;
        }
        for dark in [false, true] {
            let name = format!("{}.{}.png", story.name, if dark { "dark" } else { "light" });
            shoot(&mut app, window, ix, dark)?.save(dir.join(&name))?;
            names.push(name);
        }
    }
    std::fs::write(dir.join("index.html"), index(&names))?;
    println!("{} shots in {}", names.len(), dir.display());
    Ok(())
}

/// One story in one theme, with its probed states pasted in, cut to the sheet.
fn shoot(app: &mut HeadlessAppContext, window: AnyWindowHandle, story: usize, dark: bool) -> Fallible<RgbaImage> {
    app.update_window(window, |view, window, cx| {
        if let Ok(stage) = view.downcast::<Stage>() {
            stage.update(cx, |stage, cx| {
                stage.show(story, cx);
                stage.set_dark(dark, window, cx);
            });
        }
        window.blur(cx);
    })?;
    pointer(app, window, point(px(-10.), px(-10.)), Press::None)?;
    // The first frame starts the animations; the clock runs them to their end.
    frame(app, window)?;
    app.advance_clock(SETTLE);
    app.run_until_parked();
    let mut shot = frame(app, window)?;
    let (probes, sheet, scale) = app.update_window(window, |view, window, cx| {
        let layout = view.downcast::<Stage>().map(|stage| stage.read(cx).layout.clone());
        let (probes, sheet) = layout.map_or((Vec::new(), None), |layout| {
            let layout = layout.borrow();
            (layout.probes.clone(), layout.sheet)
        });
        (probes, sheet, window.scale_factor())
    })?;
    for probed in probes {
        let probe_shot = probe(app, window, probed)?;
        paste(&mut shot, &probe_shot, grown(probed.bounds, PROBE_MARGIN), scale);
    }
    let sheet = sheet.unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(HEIGHT))));
    Ok(crop(&shot, sheet, scale))
}

/// The frame with `probed`'s state: hovered, pressed, or focused from the keyboard. Leaves the pointer outside the
/// window, and no focus.
fn probe(app: &mut HeadlessAppContext, window: AnyWindowHandle, probed: Probed) -> Fallible<RgbaImage> {
    let middle = probed.bounds.center();
    let away = point(px(-10.), px(-10.));
    match probed.probe {
        Probe::Hover => pointer(app, window, middle, Press::None)?,
        Probe::Press => pointer(app, window, middle, Press::Down)?,
        Probe::Focus => {
            // A click focuses the piece; a key press turns the focus ring on (GPUI shows it after keyboard input).
            pointer(app, window, middle, Press::Click)?;
            pointer(app, window, away, Press::None)?;
            app.update_window(window, |_, window, cx| {
                if let Ok(key) = Keystroke::parse("f19") {
                    window.dispatch_keystroke(key, cx);
                }
            })?;
        }
    }
    app.advance_clock(PROBE_SETTLE);
    app.run_until_parked();
    let shot = frame(app, window)?;
    pointer(
        app,
        window,
        away,
        if probed.probe == Probe::Press {
            Press::Up
        } else {
            Press::None
        },
    )?;
    app.update_window(window, |_, window, cx| window.blur(cx))?;
    app.advance_clock(PROBE_SETTLE);
    app.run_until_parked();
    Ok(shot)
}

#[derive(Clone, Copy, PartialEq)]
enum Press {
    None,
    Down,
    Up,
    Click,
}

/// Move the pointer to `at`, then press, release, or both there.
fn pointer(app: &mut HeadlessAppContext, window: AnyWindowHandle, at: Point<Pixels>, press: Press) -> Fallible<()> {
    let modifiers = Modifiers::default();
    let down = PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers,
        click_count: 1,
        first_mouse: false,
    });
    let up = PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers,
        click_count: 1,
    });
    let mut events = vec![PlatformInput::MouseMove(MouseMoveEvent {
        position: at,
        pressed_button: (press == Press::Up).then_some(MouseButton::Left),
        modifiers,
    })];
    match press {
        Press::None => {}
        Press::Down => events.push(down),
        Press::Up => events.push(up),
        Press::Click => events.extend([down, up]),
    }
    app.update_window(window, |_, window, cx| {
        for event in events {
            window.dispatch_event(event, cx);
        }
    })?;
    app.run_until_parked();
    Ok(())
}

/// Draw the window now, and read back what it drew.
fn frame(app: &mut HeadlessAppContext, window: AnyWindowHandle) -> Fallible<RgbaImage> {
    let image = app.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.render_to_image()
    })??;
    Ok(image)
}

fn grown(bounds: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.origin.x - px(by), bounds.origin.y - px(by)),
        size(bounds.size.width + px(2. * by), bounds.size.height + px(2. * by)),
    )
}

/// `bounds` in the image's device pixels, kept inside it: (x, y, width, height).
fn device_rect(image: &RgbaImage, bounds: Bounds<Pixels>, scale: f32) -> (u32, u32, u32, u32) {
    let clamp = |value: f32, max: u32| (value * scale).round().clamp(0., max as f32) as u32;
    let (x0, y0) = (
        clamp(f32::from(bounds.left()), image.width()),
        clamp(f32::from(bounds.top()), image.height()),
    );
    let (x1, y1) = (
        clamp(f32::from(bounds.right()), image.width()),
        clamp(f32::from(bounds.bottom()), image.height()),
    );
    (x0, y0, x1 - x0, y1 - y0)
}

fn paste(onto: &mut RgbaImage, from: &RgbaImage, bounds: Bounds<Pixels>, scale: f32) {
    let (x, y, width, height) = device_rect(from, bounds, scale);
    for dy in 0..height {
        for dx in 0..width {
            onto.put_pixel(x + dx, y + dy, *from.get_pixel(x + dx, y + dy));
        }
    }
}

fn crop(image: &RgbaImage, bounds: Bounds<Pixels>, scale: f32) -> RgbaImage {
    let (x, y, width, height) = device_rect(image, bounds, scale);
    image::imageops::crop_imm(image, x, y, width.max(1), height.max(1)).to_image()
}

/// A page that shows every shot, light beside dark.
fn index(names: &[String]) -> String {
    let mut page = String::from(
        "<!doctype html><meta charset=utf-8><title>Nexus UI gallery shots</title>\
         <style>body{font:14px system-ui;margin:24px;background:#888}img{max-width:49%;vertical-align:top}\
         h2{font-size:14px;margin:24px 0 8px}</style>\n",
    );
    for pair in names.chunks(2) {
        let story = pair[0].split('.').next().unwrap_or_default();
        page.push_str(&format!("<h2>{story}</h2>"));
        for name in pair {
            page.push_str(&format!("<img src=\"{name}\" alt=\"{name}\"> "));
        }
        page.push('\n');
    }
    page
}

/// Compare the PNG files in `before` and `after`. Writes, for each one that changed, the after picture with the
/// changed pixels in red to `out`. Answers how many changed, and prints one line for each.
pub fn diff(before: &Path, after: &Path, out: &Path) -> Fallible<usize> {
    let mut changed = 0;
    let mut names: Vec<_> = std::fs::read_dir(after)?
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .filter(|name| name.ends_with(".png"))
        .collect();
    names.sort();
    for name in names {
        let new = image::open(after.join(&name))?.to_rgba8();
        let Ok(old) = image::open(before.join(&name)) else {
            println!("new       {name}");
            continue;
        };
        let old = old.to_rgba8();
        let (pixels, picture) = compare(&old, &new);
        if pixels == 0 {
            continue;
        }
        changed += 1;
        std::fs::create_dir_all(out)?;
        picture.save(out.join(&name))?;
        println!("changed   {name}: {pixels} pixels");
    }
    println!("{changed} changed");
    Ok(changed)
}

/// How many pixels differ by more than a rounding step, and `new` with those pixels in red over a faded copy. Two
/// pictures of different sizes differ everywhere.
fn compare(old: &RgbaImage, new: &RgbaImage) -> (usize, RgbaImage) {
    let mut picture = RgbaImage::new(new.width(), new.height());
    let mut pixels = 0;
    for (x, y, after) in new.enumerate_pixels() {
        let before = (x < old.width() && y < old.height()).then(|| old.get_pixel(x, y));
        let moved = before.is_none_or(|before| before.0.iter().zip(after.0).any(|(a, b)| a.abs_diff(b) > 2));
        let faded = Rgba([after[0] / 3 + 170, after[1] / 3 + 170, after[2] / 3 + 170, 255]);
        if moved {
            pixels += 1;
        }
        picture.put_pixel(x, y, if moved { Rgba([230, 30, 30, 255]) } else { faded });
    }
    if old.dimensions() != new.dimensions() {
        pixels = pixels.max(1);
    }
    (pixels, picture)
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
    use core::prelude::v1::test;

    #[test]
    fn a_diff_counts_only_pixels_past_rounding() {
        let old = RgbaImage::from_pixel(4, 2, Rgba([100, 100, 100, 255]));
        let mut new = old.clone();
        new.put_pixel(0, 0, Rgba([102, 100, 100, 255]));
        assert_eq!(compare(&old, &new).0, 0, "a rounding step is no change");
        new.put_pixel(3, 1, Rgba([0, 0, 0, 255]));
        let (pixels, picture) = compare(&old, &new);
        assert_eq!(pixels, 1);
        assert_eq!(*picture.get_pixel(3, 1), Rgba([230, 30, 30, 255]));
        let wider = RgbaImage::from_pixel(5, 2, Rgba([100, 100, 100, 255]));
        assert!(compare(&old, &wider).0 > 0, "a size change is a change");
    }
}
