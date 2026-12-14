use super::*;
use core::prelude::v1::test;

#[test]
fn edits_during_a_save_are_kept_for_the_next_save() {
    let mut cx = super::super::tests::test_app();
    let window = cx.add_window(SubsessionsPage::new);
    cx.update_window(window.into(), |page, window, cx| {
        page.downcast::<SubsessionsPage>()
            .expect("Subsessions page")
            .update(cx, |page, cx| {
                page.saving = true;
                page.watch_notice.number.update(cx, |state, cx| {
                    state.set_value("23", window, cx);
                    cx.emit(InputEvent::Change);
                });
            });
    })
    .expect("open window");
    cx.run_until_parked();
    cx.update_window(window.into(), |page, window, cx| {
        page.downcast::<SubsessionsPage>()
            .expect("Subsessions page")
            .update(cx, |page, cx| {
                let limit = page.finish_save(Ok(page.settings.clone()), window, cx);
                assert_eq!(limit.and_then(WatchNoticeLimit::cap), Some(23));
                assert_eq!(page.watch_notice.number.read(cx).value().as_ref(), "23");
                assert!(!page.watch_notice.queued);
            });
    })
    .expect("open window");
}

#[test]
fn first_unlimited_choice_asks_and_cancel_restores_the_old_value() {
    let mut cx = super::super::tests::test_app();
    let window = cx.add_window(SubsessionsPage::new);
    cx.update_window(window.into(), |page, window, cx| {
        page.downcast::<SubsessionsPage>()
            .expect("Subsessions page")
            .update(cx, |page, cx| {
                page.watch_notice
                    .number
                    .update(cx, |state, cx| state.set_value("Unlimited", window, cx));
                assert_eq!(page.watch_notice.choose(&page.settings, window, cx), None);
                assert!(page.watch_notice.confirming);
                page.watch_notice.sync(&page.settings, window, cx);
                assert_eq!(page.watch_notice.number.read(cx).value().as_ref(), "Unlimited");

                page.watch_notice.cancel(page.settings.watch_notice_limit, window, cx);
                assert!(!page.watch_notice.confirming);
                assert_eq!(page.watch_notice.number.read(cx).value().as_ref(), "10");
                assert_eq!(page.settings.watch_notice_limit.cap(), Some(10));
                assert!(!page.settings.watch_notice_unlimited_confirmed);
            });
    })
    .expect("open window");
}

#[test]
fn a_saved_confirmation_skips_the_next_prompt_after_reload() {
    let mut cx = super::super::tests::test_app();
    let window = cx.add_window(SubsessionsPage::new);
    cx.update_window(window.into(), |page, window, cx| {
        page.downcast::<SubsessionsPage>()
            .expect("Subsessions page")
            .update(cx, |page, cx| {
                save_choice(&mut page.settings, WatchNoticeLimit::UNLIMITED);
                assert!(page.settings.watch_notice_unlimited_confirmed);
                save_choice(&mut page.settings, WatchNoticeLimit::default());
                let json = serde_json::to_value(&page.settings).expect("save settings");
                assert_eq!(json["watchNoticeUnlimitedConfirmed"], true);
                page.settings = serde_json::from_value(json).expect("reload settings");

                page.watch_notice
                    .number
                    .update(cx, |state, cx| state.set_value("Unlimited", window, cx));
                assert_eq!(
                    page.watch_notice.choose(&page.settings, window, cx),
                    Some(WatchNoticeLimit::UNLIMITED)
                );
                assert!(!page.watch_notice.confirming);
            });
    })
    .expect("open window");
}

#[test]
fn watch_notice_input_accepts_whole_numbers_and_unlimited() {
    for (text, cap) in [("1", Some(1)), (" 1000 ", Some(1000)), ("unlimited", None)] {
        assert_eq!(parse(text).expect("valid input").cap(), cap);
    }
    for text in ["", "0", "1001", "-1", "1.5", "one"] {
        assert_eq!(parse(text), None, "{text:?}");
    }
}
