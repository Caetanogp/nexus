//! What the window draws while 200 tokens stream into an open chat, and how long each part takes. Ignored by default:
//! run it with `cargo test -p nexus-desktop-gpui frame_cost_streaming -- --ignored --nocapture --test-threads=1` and
//! compare the line before and after a change. The counts are exact; timing on a shared machine is rough.
use super::{Probe, ask, delta, fixture, named};
use crate::workspace::Entry;
use gpui_kit::TestAppContext;
use std::time::Instant;

/// Stored messages before the question, so the transcript has rows to keep.
const HISTORY: usize = 20;
const TOKENS: usize = 200;

#[gpui_kit::test]
#[ignore = "a measurement, not a check"]
fn frame_cost_streaming_200_tokens(cx: &mut TestAppContext) {
    streaming(cx, false);
}

/// The same with motion reduced: the activity pill's dot holds still, so it does not draw the composer on its own
/// clock, and a token's frame keeps the composer cached (`composer_cache.rs`).
#[gpui_kit::test]
#[ignore = "a measurement, not a check"]
fn frame_cost_streaming_200_tokens_still(cx: &mut TestAppContext) {
    streaming(cx, true);
}

fn streaming(cx: &mut TestAppContext, still: bool) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    cx.update(|_, cx| cx.set_reduce_motion(still));
    workspace.update(cx, |workspace, cx| {
        let entries = (1..=HISTORY)
            .map(|id| {
                if id % 2 == 1 {
                    Entry::user(id, format!("Question {id}"))
                } else {
                    Entry::answer(
                        id,
                        &format!("An answer with `code` and a [link](https://example.test/{id})."),
                        false,
                        cx,
                    )
                }
            })
            .collect();
        workspace.open_chat.set_entries(entries, cx);
        workspace.open_chat.set_next_id(HISTORY, cx);
    });
    let asked = ask(&workspace, cx, &probe, "Question");
    named(&probe, &asked, "a");
    delta(&probe, &asked, "w ");
    cx.run_until_parked();
    crate::measure::renders::reply_started();
    let mut frames_us: Vec<u128> = Vec::with_capacity(TOKENS);
    for n in 0..TOKENS {
        let start = Instant::now();
        delta(&probe, &asked, &format!("w{n} "));
        // The test window draws what the token changed before it parks.
        cx.run_until_parked();
        frames_us.push(start.elapsed().as_micros());
    }
    let summary = crate::measure::renders::reply_summary();
    frames_us.sort_unstable();
    let total: u128 = frames_us.iter().sum();
    println!(
        "frame_cost streaming {TOKENS} tokens{}: {:.1} ms in all, p50 {:.2} ms, p95 {:.2} ms a token; {summary}",
        if still { ", motion reduced" } else { "" },
        total as f64 / 1000.0,
        frames_us[TOKENS / 2] as f64 / 1000.0,
        frames_us[TOKENS * 95 / 100] as f64 / 1000.0,
    );
}

/// The same frames without the token's own work: what the window's draw costs when only the chat's entries change,
/// and when only the window title changes (the main area's draw with no transcript in it).
#[gpui_kit::test]
#[ignore = "a measurement, not a check"]
fn frame_cost_streaming_parts(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let asked = ask(&workspace, cx, &probe, "Question");
    named(&probe, &asked, "a");
    for n in 0..TOKENS {
        delta(&probe, &asked, &format!("w{n} "));
    }
    cx.run_until_parked();
    let entries = workspace.read_with(cx, |workspace, _| workspace.open_chat.entries_entity().clone());
    // A tick of the composer's breathing dot: it drew the whole composer, and now draws only its marks' view
    // (`composer_marks.rs`).
    let (composer, marks) = workspace.read_with(cx, |workspace, _| {
        (workspace.composer.view.clone(), workspace.composer.marks_view.clone())
    });
    for (what, notify) in [
        (
            "the entries alone",
            Box::new(|cx: &mut gpui_kit::VisualTestContext| entries.update(cx, |_, cx| cx.notify()))
                as Box<dyn Fn(&mut gpui_kit::VisualTestContext)>,
        ),
        (
            "the composer alone",
            Box::new(move |cx: &mut gpui_kit::VisualTestContext| composer.update(cx, |_, cx| cx.notify())),
        ),
        (
            "the composer's marks alone",
            Box::new(move |cx: &mut gpui_kit::VisualTestContext| marks.update(cx, |_, cx| cx.notify())),
        ),
        (
            "the title alone",
            Box::new(|cx: &mut gpui_kit::VisualTestContext| {
                workspace.update(cx, |workspace, cx| workspace.notify_title(cx))
            }),
        ),
    ] {
        crate::measure::renders::reply_started();
        let start = Instant::now();
        for _ in 0..TOKENS {
            notify(cx);
            cx.run_until_parked();
        }
        let ms = start.elapsed().as_secs_f64() * 1000.;
        println!(
            "frame_cost {TOKENS} frames of {what}: {:.2} ms a frame; {}",
            ms / TOKENS as f64,
            crate::measure::renders::reply_summary()
        );
    }
}
