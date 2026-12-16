use super::*;
use core::prelude::v1::test;

pub(super) fn test_app() -> TestAppContext {
    let cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::Theme(Palette::for_choice(
            crate::palette::ThemeChoice::System,
            WindowAppearance::Light,
        )));
    });
    cx
}

#[test]
fn switches_reveal_only_their_dependent_settings() {
    let mut cx = test_app();
    let window = cx.add_window(SubsessionsPage::new);
    cx.update_window(window.into(), |page, _, cx| {
        let page = page.downcast::<SubsessionsPage>().expect("Subsessions page");
        page.update(cx, |page, _| {
            assert!(page.visible());
            page.settings.subsessions = Some(false);
            assert!(!page.visible());
            page.settings.subsessions = Some(true);
            assert!(page.visible());
        });
    })
    .expect("open window");
}
