use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use gpui_kit::{Empty, TestAppContext, WindowVisibility};
use nexus_desktop_ui::palette::{Palette, Theme, ThemeChoice};

use crate::page::{ResourcesPage, Tab};
use crate::test_host::FakeHost;

#[gpui_kit::test]
async fn samples_this_computer_until_the_page_drops_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let sampling = cx.new(Sampling::new);
    // Real reads of /proc run on the background executor; give them real time.
    for _ in 0..40 {
        if sampling.read_with(cx, |sampling, _| {
            sampling.latest().is_some() || sampling.error().is_some()
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        cx.executor().advance_clock(Duration::from_millis(800));
        cx.run_until_parked();
    }
    sampling.read_with(cx, |sampling, _| {
        if cfg!(target_os = "linux") {
            let latest = sampling.latest().expect("a sample on Linux");
            assert!(latest.system.cpus > 0);
            assert!(latest.procs.iter().any(|process| process.pid == std::process::id()));
            assert_eq!(sampling.history().len(), 1);
        } else {
            assert!(sampling.error().is_some());
        }
    });
    drop(sampling);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_landed_sample_is_the_latest_and_in_the_history(cx: &mut TestAppContext) {
    let sampling = cx.new(|_| Sampling::idle());
    sampling.update(cx, |sampling, _| {
        let usage = Usage {
            rss_mb: 300,
            ..Usage::default()
        };
        sampling.land(
            1_000,
            SystemUsage {
                cpu_busy: 40.0,
                ..SystemUsage::default()
            },
            Vec::new(),
            HashMap::from([("t_a".to_string(), usage)]),
        );
        assert_eq!(sampling.latest().map(|latest| latest.sessions["t_a"].rss_mb), Some(300));
        assert_eq!(sampling.history().recent_cpu().map(|cpu| cpu.computer), Some(40.0));
        assert!(!sampling.running());
    });
}

#[gpui_kit::test]
async fn pauses_while_every_window_is_hidden_and_resumes_when_one_shows(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let window = cx.add_window(|_, _| Empty);
    let sampling = cx.new(Sampling::new);
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&sampling, move |_, event: &SamplingEvent, _| {
            if matches!(event, SamplingEvent::Paused | SamplingEvent::Resumed) {
                events.borrow_mut().push(event.clone());
            }
        })
    });
    cx.simulate_window_visibility_change(window.into(), WindowVisibility::Hidden);
    // The next tick sees no visible window. A sample may be under way: give it real time.
    for _ in 0..40 {
        cx.executor().advance_clock(EVERY.max(PRIME));
        cx.run_until_parked();
        if sampling.read_with(cx, |sampling, _| sampling.paused()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    sampling.read_with(cx, |sampling, _| {
        assert!(sampling.paused() || sampling.error().is_some());
    });
    if sampling.read_with(cx, |sampling, _| sampling.error().is_some()) {
        // Not Linux: sampling stopped before it could pause.
        return;
    }
    assert_eq!(*events.borrow(), [SamplingEvent::Paused]);
    assert!(
        sampling.read_with(cx, |sampling, _| sampling.running()),
        "paused, not stopped"
    );

    // The window shows: its signal wakes the sampler at once, without the paused check's timer.
    cx.simulate_window_visibility_change(window.into(), WindowVisibility::Visible);
    cx.run_until_parked();
    assert!(!sampling.read_with(cx, |sampling, _| sampling.paused()));
    assert_eq!(*events.borrow(), [SamplingEvent::Paused, SamplingEvent::Resumed]);
    drop(sampling);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn no_window_is_not_hidden(cx: &mut TestAppContext) {
    assert!(!cx.update(all_hidden));
    let window = cx.add_window(|_, _| Empty);
    assert!(!cx.update(all_hidden));
    cx.simulate_window_visibility_change(window.into(), WindowVisibility::Hidden);
    assert!(cx.update(all_hidden));
}

#[gpui_kit::test]
fn two_pages_share_one_sampler_until_the_last_closes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(
            ThemeChoice::Dark,
            gpui_kit::WindowAppearance::Dark,
        )))
    });
    let open = |cx: &mut TestAppContext| {
        let window = cx.add_window(|_, cx| ResourcesPage::new(FakeHost::with(Vec::new()), Tab::Sessions, cx));
        let page = window.root(cx).expect("the page");
        (window, page)
    };
    let (first_window, first) = open(cx);
    let (second_window, second) = open(cx);
    let sampler =
        |page: &Entity<ResourcesPage>, cx: &mut TestAppContext| page.read_with(cx, |page, _| page.sampling.clone());
    let shared = sampler(&first, cx);
    assert_eq!(shared.entity_id(), sampler(&second, cx).entity_id());
    let weak = shared.downgrade();
    drop(shared);

    // One page closes: the other still samples.
    first_window.update(cx, |_, window, _| window.remove_window()).ok();
    drop(first);
    cx.run_until_parked();
    assert!(weak.upgrade().is_some());

    // The last closes: the sampler drops, and its task with it.
    let page = second.downgrade();
    second_window.update(cx, |_, window, _| window.remove_window()).ok();
    drop(second);
    cx.run_until_parked();
    // Dropped entities are released when effects flush.
    cx.update(|_| {});
    assert!(page.upgrade().is_none(), "the window let its page go");
    assert!(weak.upgrade().is_none(), "closing the last page stops sampling");
    // The next page starts a new one.
    let next = cx.update(Sampling::shared);
    assert_ne!(next.downgrade().entity_id(), weak.entity_id());
}
