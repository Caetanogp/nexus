//! The agent's browser in a cloud session's pane, with pushed tabs and frames and no machine.

use core::prelude::v1::test;

use super::*;

fn tabs(active: Option<&str>, ids: &[&str], seq: u64) -> Tabs {
    Tabs {
        thread: "t".into(),
        seq,
        active: active.map(str::to_string),
        tabs: ids
            .iter()
            .map(|id| Tab {
                tab: (*id).into(),
                url: format!("https://{id}.example/"),
                title: String::new(),
                loading: false,
            })
            .collect(),
    }
}

fn frame(tab: &str, seq: u64, media: &str, data: &str) -> Frame {
    Frame {
        tab: tab.into(),
        media_type: media.into(),
        data: data.into(),
        seq,
    }
}

/// A small red JPEG, as the host sends a frame.
fn jpeg() -> String {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .expect("a jpeg");
    STANDARD.encode(bytes.into_inner())
}

#[test]
fn the_pane_shows_the_picked_tab_else_the_agents() {
    let open = tabs(Some("t2"), &["t1", "t2"], 3);
    assert_eq!(shown_tab(&open, None).as_deref(), Some("t2"));
    assert_eq!(shown_tab(&open, Some("t1")).as_deref(), Some("t1"));
    // A picked tab that closed falls back to the agent's.
    assert_eq!(shown_tab(&open, Some("t9")).as_deref(), Some("t2"));
    assert_eq!(shown_tab(&tabs(None, &["t1"], 1), None).as_deref(), Some("t1"));
    assert_eq!(shown_tab(&tabs(None, &[], 1), None), None);
}

#[test]
fn a_frame_is_wanted_only_when_the_tabs_changed_or_another_tab_shows() {
    let open = tabs(Some("t1"), &["t1", "t2"], 4);
    assert!(wants_frame(&open, "t1", None));
    assert!(wants_frame(&open, "t1", Some(("t1", 3))));
    assert!(wants_frame(&open, "t2", Some(("t1", 4))));
    assert!(!wants_frame(&open, "t1", Some(("t1", 4))));
}

#[test]
fn a_frame_is_asked_for_only_after_the_pane_drew_the_push_and_waits_after_a_failure() {
    let start = Instant::now();
    let later = |ms| start + Duration::from_millis(ms);
    let mut view = MachineView::default();
    assert!(!view.take(None, start), "no browser yet");
    assert_eq!(view.ask(later(1)), None);

    let open = tabs(Some("t1"), &["t1"], 1);
    assert!(view.take(Some(open.clone()), later(10)), "a push draws the pane");
    assert_eq!(view.ask(later(5)), None, "hidden: it did not draw since the push");
    assert_eq!(view.ask(later(20)).as_deref(), Some("t1"));
    assert_eq!(view.ask(later(20)), None, "one is on its way");

    // It failed: the next one waits, and the pane must show then.
    view.asking = false;
    view.failed = Some(later(30));
    assert!(!view.take(Some(open.clone()), later(1000)));
    assert_eq!(view.ask(later(1000)), None);
    assert!(view.take(Some(open), later(30) + RETRY));
    assert_eq!(view.ask(later(1000)), None, "hidden since");
    assert!(view.ask(later(40) + RETRY).is_some());
}

#[test]
fn a_tab_reads_as_its_title_else_its_address() {
    let mut tab = tabs(None, &["shop"], 1).tabs.remove(0);
    assert_eq!(tab_label(&tab), "shop.example");
    tab.title = " Shop ".into();
    assert_eq!(tab_label(&tab), "Shop");
}

#[test]
fn only_a_jpeg_frame_is_drawn_and_as_bgra() {
    let image = frame_image(&frame("t1", 1, "image/jpeg", &jpeg())).expect("a frame");
    let pixel = &image.as_bytes(0).expect("pixels")[..4];
    assert!(pixel[0] < 10 && pixel[2] > 240, "blue first, red third: {pixel:?}");
    assert!(frame_image(&frame("t1", 1, "image/png", &jpeg())).is_err());
    assert!(frame_image(&frame("t1", 1, "image/jpeg", "not base64!")).is_err());
    assert!(frame_image(&frame("t1", 1, "image/jpeg", "aGVsbG8=")).is_err());
}

#[gpui_kit::test]
fn a_cloud_sessions_pane_follows_the_agents_tabs_and_shows_their_frame(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(Palette::for_choice(
            crate::palette::ThemeChoice::Dark,
            WindowAppearance::Dark,
        )));
    });
    let (browser, cx) = cx.add_window_view(|window, cx| {
        Browser::new(
            "machine-view".into(),
            Some(Place::Cloud("m_cloud".into())),
            nexus_browser::profile::Profile::new("machine-view-test", "machine", false),
            None,
            window,
            cx,
        )
    });
    let palette = cx.update(|_, cx| cx.global::<crate::pages::Theme>().0);
    browser.update(cx, |browser, cx| {
        assert!(browser._machine.is_some(), "a cloud session follows its machine");
        assert!(browser.render_machine(palette, cx).is_none(), "no browser yet");
        let asked = browser.machine_tabs(Some(tabs(Some("t1"), &["t1", "t2"], 1)), cx);
        assert_eq!(asked, None, "not drawn since the push");
    });
    // The push drew the pane again, so it shows and asks.
    cx.run_until_parked();
    browser.update(cx, |browser, cx| {
        assert!(browser.render_machine(palette, cx).is_some());
        let asked = browser.machine_tabs(Some(tabs(Some("t1"), &["t1", "t2"], 1)), cx);
        assert_eq!(asked.as_deref(), Some("t1"));
        let shot = frame("t1", 1, "image/jpeg", &jpeg());
        let image = frame_image(&shot).expect("a frame");
        browser.machine_frame(Ok((shot, image)), cx);
        let asked = browser.machine_tabs(Some(tabs(Some("t1"), &["t1", "t2"], 1)), cx);
        assert_eq!(asked, None, "the frame is the latest");
    });
    // It draws with the frame.
    cx.run_until_parked();
}
