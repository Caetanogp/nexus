// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{pick_effort, render_effort_menu};
use crate::form::CodeForm;
use crate::host::NewSessionHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::{Palette, ThemeChoice};
use nexus_workbench::event::Effort;

/// A window that shows only the effort menu, and counts what the menu asks of it.
#[derive(Default)]
struct FakeHost {
    form: CodeForm,
    closed: usize,
}

impl NewSessionHost for FakeHost {
    fn form(&self) -> &CodeForm {
        &self.form
    }

    fn form_mut(&mut self) -> &mut CodeForm {
        &mut self.form
    }

    fn launch_box(&self, id: &'static str, width: f32, _: Palette, _: &mut Context<Self>) -> Stateful<Div> {
        div().id(id).debug_selector(move || id.into()).w(px(width))
    }

    fn close_launch_menu(&mut self, _: &mut Context<Self>) {
        self.closed += 1;
    }
}

impl Render for FakeHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        let efforts = [(Effort::Low, "Low"), (Effort::High, "High")];
        div().child(render_effort_menu(self, &efforts, palette, cx))
    }
}

#[gpui_kit::test]
fn the_menu_draws_in_the_hosts_box(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, cx) = cx.add_window_view(|_, _| FakeHost::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let menu = cx.debug_bounds("launch-effort-menu").expect("the host's box is drawn");
    assert_eq!(menu.size.width, px(240.));
}

#[gpui_kit::test]
fn a_pick_sets_the_effort_remembers_the_model_and_closes_the_menu(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (host, cx) = cx.add_window_view(|_, _| FakeHost::default());
    host.update(cx, |host, cx| pick_effort(host, Some(Effort::High), cx));
    host.read_with(cx, |host, _| {
        assert_eq!(host.form.effort, Some(Effort::High));
        assert!(
            host.form.pick_revisions.models.contains_key(&host.form.agent),
            "the pick counts as a model pick"
        );
        assert_eq!(host.closed, 1);
    });
    host.update(cx, |host, cx| pick_effort(host, None, cx));
    host.read_with(cx, |host, _| {
        assert_eq!(host.form.effort, None, "Default clears the effort");
        assert_eq!(host.closed, 2);
    });
}
