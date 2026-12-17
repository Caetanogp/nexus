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

/// Unlimited is the default, so the field shows it, and choosing it after a number saves at once with no warning.
#[test]
fn unlimited_is_shown_by_default_and_chosen_without_a_prompt() {
    let mut cx = super::super::tests::test_app();
    let window = cx.add_window(SubsessionsPage::new);
    cx.update_window(window.into(), |page, window, cx| {
        page.downcast::<SubsessionsPage>()
            .expect("Subsessions page")
            .update(cx, |page, cx| {
                assert_eq!(page.watch_notice.number.read(cx).value().as_ref(), "Unlimited");
                page.settings.watch_notice_limit = WatchNoticeLimit::try_from(Some(10)).expect("valid cap");
                page.watch_notice
                    .number
                    .update(cx, |state, cx| state.set_value("Unlimited", window, cx));
                assert_eq!(
                    page.watch_notice.choose(&page.settings, window, cx),
                    Some(WatchNoticeLimit::UNLIMITED)
                );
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
