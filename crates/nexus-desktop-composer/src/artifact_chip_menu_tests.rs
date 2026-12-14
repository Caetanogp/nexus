use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Modifiers, MouseButton, TestAppContext, Window, WindowAppearance, div, px};
use serde_json::json;

use super::{ArtifactActions, ChipMenu, chip_actions};
use nexus_desktop_services::artifact_refs::{ArtifactRef, Target};
use nexus_desktop_services::attachments::{Attachment, Draft};
use nexus_desktop_services::library::{Action, Lists};
use nexus_desktop_ui::palette::{Palette, ThemeChoice};

/// The chip has no Open or Share buttons of its own, so its menu keeps Share; like a page card's, it never ends access.
#[test]
fn the_menu_keeps_share_and_never_ends_access() {
    let share = json!({ "artifacts": [{ "id": "art_1", "kind": "page", "pageId": "pag_1", "mine": true,
        "url": "/app/acme/artifacts/art_1" }] });
    let pages = json!({ "pages": [{ "id": "pag_1", "title": "Plan" }] });
    let lists = Lists::from_responses(&json!({}), &share, Some(&pages), None);
    let row = lists.item_for(None, Some("pag_1")).expect("your page");
    let actions = chip_actions(row, true);
    assert!(actions.contains(&Action::Share), "Share stays: {actions:?}");
    for gone in [Action::Open, Action::Revoke, Action::Delete] {
        assert!(!actions.contains(&gone), "{gone:?} is in the menu: {actions:?}");
    }
    let groups: Vec<u8> = actions.iter().map(|action| action.group()).collect();
    assert!(groups.is_sorted(), "rows run in their groups' order: {actions:?}");
}

fn reference() -> ArtifactRef {
    ArtifactRef {
        title: "Workbench: browse a session's artifacts".into(),
        kind: "Doc".into(),
        target: Target::Page("pag_1".into()),
        version: Some(2),
        link: Some("/app/acme/pages/pag_1".into()),
    }
}

/// A sent message's chips, with actions that record what they were asked to do.
struct Chips {
    draft: Draft,
    actions: ArtifactActions,
}

impl Render for Chips {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        div().w(px(640.)).child(crate::attachment_chips::artifact_chips(
            "sent-1",
            &self.draft,
            palette,
            None,
            None,
            None,
            Some(self.actions.clone()),
        ))
    }
}

struct Record {
    opened: Rc<RefCell<Vec<Option<u32>>>>,
    menus: Rc<RefCell<usize>>,
}

fn chips(cx: &mut TestAppContext) -> (Record, &mut gpui_kit::VisualTestContext) {
    cx.update(gpui_kit::init);
    let (opened, menus) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(0)));
    let (open_log, menu_log) = (opened.clone(), menus.clone());
    let actions = ArtifactActions {
        open: Rc::new(move |reference, _, _| open_log.borrow_mut().push(reference.version)),
        menu: Some(ChipMenu {
            build: Rc::new(move |menu, _, _, _| {
                *menu_log.borrow_mut() += 1;
                menu
            }),
            warm: Rc::new(|_| {}),
        }),
    };
    let mut draft = Draft::default();
    let _ = draft.add_artifacts(vec![Attachment::artifact(reference(), None)]);
    let (_, cx) = cx.add_window_view(|_, _| Chips { draft, actions });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (Record { opened, menus }, cx)
}

/// A click on the chip's title opens the Artifact at the version it was added at.
#[gpui_kit::test]
fn a_click_on_the_chip_opens_the_attached_version(cx: &mut TestAppContext) {
    let (record, cx) = chips(cx);
    let chip = cx.debug_bounds("artifact-chip").expect("the artifact shows as a chip");
    cx.simulate_click(
        chip.origin + gpui_kit::point(px(20.), chip.size.height / 2.),
        Modifiers::none(),
    );
    assert_eq!(*record.opened.borrow(), vec![Some(2)]);
}

/// The ⋯ opens the menu; its press and click stay off the chip, so the Artifact does not open too.
#[gpui_kit::test]
fn the_more_button_opens_the_menu_not_the_artifact(cx: &mut TestAppContext) {
    let (record, cx) = chips(cx);
    let more = cx.debug_bounds("artifact-chip-more").expect("a sent chip has a ⋯");
    let chip = cx.debug_bounds("artifact-chip").expect("the chip");
    assert!(
        more.origin.x + more.size.width <= chip.origin.x + chip.size.width,
        "the ⋯ sits inside the chip"
    );
    cx.simulate_mouse_down(more.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(more.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(record.opened.borrow().is_empty(), "the ⋯ opened the Artifact");
    assert_eq!(*record.menus.borrow(), 1, "the ⋯ built the menu once");
}

/// A right-click on the chip opens the same menu.
#[gpui_kit::test]
fn a_right_click_opens_the_same_menu(cx: &mut TestAppContext) {
    let (record, cx) = chips(cx);
    let chip = cx.debug_bounds("artifact-chip").expect("the chip");
    let at = chip.origin + gpui_kit::point(px(20.), chip.size.height / 2.);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*record.menus.borrow(), 1);
    assert!(record.opened.borrow().is_empty());
}
