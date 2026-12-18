//! `nexus-gallery`: each piece of Nexus Desktop's UI in its states, in a window, or drawn to PNG files with no
//! display. README.md says how to run it and how to add a story.

mod gallery;
mod sheet;
mod shots;
mod stage;
mod stories;
mod theme;

use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::*;
use nexus_desktop_ui::assets::Assets;

const USAGE: &str = "\
nexus-gallery [--story NAME] [--dark]       open the gallery's window
nexus-gallery --shots DIR [--story NAME]... draw each story, light and dark, to DIR/<story>.<theme>.png
nexus-gallery --diff BEFORE AFTER [--out DIR] compare two shot folders; write the changed pixels to DIR
nexus-gallery --list                        print the story names
  --exit-after-first-frame                  quit after the window's first frame, printing the launch time";

#[derive(Debug, Default, PartialEq)]
struct Args {
    stories: Vec<String>,
    dark: bool,
    shots: Option<PathBuf>,
    diff: Option<(PathBuf, PathBuf)>,
    out: Option<PathBuf>,
    list: bool,
    exit_after_first_frame: bool,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let value =
        |args: &mut dyn Iterator<Item = String>, flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--story" => parsed.stories.push(value(&mut args, "--story")?),
            "--dark" => parsed.dark = true,
            "--shots" => parsed.shots = Some(value(&mut args, "--shots")?.into()),
            "--diff" => {
                let before = value(&mut args, "--diff")?;
                let after = value(&mut args, "--diff")?;
                parsed.diff = Some((before.into(), after.into()));
            }
            "--out" => parsed.out = Some(value(&mut args, "--out")?.into()),
            "--list" => parsed.list = true,
            "--exit-after-first-frame" => parsed.exit_after_first_frame = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    for name in &parsed.stories {
        if stories::find(name).is_none() {
            return Err(format!("no story {name:?}; --list names them"));
        }
    }
    Ok(parsed)
}

fn main() {
    let started = Instant::now();
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            if !error.is_empty() {
                eprintln!("nexus-gallery: {error}");
            }
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if args.list {
        for story in stories::STORIES {
            println!("{}", story.name);
        }
        return;
    }
    let result = if let Some((before, after)) = &args.diff {
        let out = args.out.clone().unwrap_or_else(|| after.join("diff"));
        shots::diff(before, after, &out).map(|changed| {
            if changed > 0 {
                std::process::exit(1);
            }
        })
    } else if let Some(dir) = &args.shots {
        shots::run(dir, &args.stories)
    } else {
        open(&args, started);
        Ok(())
    };
    if let Err(error) = result {
        eprintln!("nexus-gallery: {error:#}");
        std::process::exit(1);
    }
}

/// The gallery's window, at the first `--story`, or the first story.
fn open(args: &Args, started: Instant) {
    let first = args.stories.first().and_then(|name| stories::find(name)).unwrap_or(0);
    let dark = args.dark;
    let exit_after_first_frame = args.exit_after_first_frame;
    gpui_kit::application().with_assets(Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        theme::init(dark, cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.), px(860.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Nexus UI gallery".into()),
                ..Default::default()
            }),
            app_id: Some("nexus-gallery".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let stage = cx.new(|_| stage::Stage::new(first, dark));
            if exit_after_first_frame {
                window.on_next_frame(move |_, cx| {
                    println!("first frame: {} ms after launch", started.elapsed().as_millis());
                    cx.quit();
                });
            }
            cx.new(|cx| gallery::Gallery::new(stage, cx))
        });
        match opened {
            Ok(window) => nexus_desktop_ui::inspector::open_at_start(window.into(), cx),
            Err(error) => {
                eprintln!("nexus-gallery: the window did not open: {error:#}");
                cx.quit();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
    use core::prelude::v1::test;

    fn args(line: &str) -> Result<Args, String> {
        parse(line.split_whitespace().map(str::to_string))
    }

    #[test]
    fn an_unknown_story_is_refused_before_anything_draws() {
        assert!(args("--shots out --story buttons").is_ok());
        assert_eq!(
            args("--story nothing"),
            Err("no story \"nothing\"; --list names them".to_string())
        );
        assert_eq!(args("--shots"), Err("--shots needs a value".to_string()));
    }
}
