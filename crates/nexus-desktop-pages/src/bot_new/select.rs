//! The New bot form's selects: a 32px field that names the choice, and its menu under it. One menu is open at a time;
//! a press outside it, Esc, or a pick in a single-choice menu closes it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box};

use super::NewBotForm;
use crate::palette::Palette;
use crate::{tokens, ui};

/// Which select's menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Select {
    Agent,
    Model,
    WorksIn,
    Audience,
    /// A GitHub trigger's repositories.
    Repos,
}

impl Select {
    fn key(self) -> &'static str {
        match self {
            Select::Agent => "agent",
            Select::Model => "model",
            Select::WorksIn => "works-in",
            Select::Audience => "audience",
            Select::Repos => "repos",
        }
    }
}

/// A form field's box: 32px high, with a hairline ring, as the form's selects.
pub(crate) fn field_frame(element: Div, palette: Palette) -> Div {
    element
        .h(px(tokens::ROW_HEIGHT))
        .rounded(px(tokens::ROW_RADIUS))
        .border_1()
        .border_color(palette.border)
}

/// A row of a select's menu: its label, an optional hint, a check when picked, and what a press does.
pub(super) struct Choice {
    pub label: SharedString,
    pub hint: Option<SharedString>,
    pub picked: bool,
    pub pick: Box<dyn Fn(&mut NewBotForm, &mut Context<NewBotForm>)>,
}

impl NewBotForm {
    /// The select `which`: the field showing `label`, and its menu of `choices` while open. `multi` keeps the menu
    /// open after a pick, as Works in does.
    pub(super) fn render_select(
        &self,
        which: Select,
        label: impl Into<SharedString>,
        choices: Vec<Choice>,
        multi: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.open == Some(which);
        let field = field_frame(h_flex(), palette)
            .w_full()
            .px(px(10.))
            .gap(px(6.))
            .text_size(px(13.))
            .bg(palette.hover)
            .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
            .child(ui::icon(Lucide::ChevronDown, palette.faint));
        let field = ui::focusable(
            div()
                .id(SharedString::from(format!("new-bot-{}", which.key())))
                .debug_selector(move || format!("new-bot-{}", which.key()))
                .cursor_pointer()
                .child(field),
            palette,
        )
        .menu_trigger(
            open,
            cx,
            move |this: &Self| this.open == Some(which),
            move |this, _, cx| {
                this.open = if this.open == Some(which) { None } else { Some(which) };
                cx.notify();
            },
        );
        let menu = open.then(|| self.render_choices(which, choices, multi, palette, cx));
        div().relative().w_full().child(field).children(menu)
    }

    fn render_choices(
        &self,
        which: Select,
        choices: Vec<Choice>,
        multi: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = choices.into_iter().enumerate().map(|(at, choice)| {
            let pick = choice.pick;
            nexus_desktop_ui::menu::menu_row(
                SharedString::from(format!("new-bot-{}-{at}", which.key())),
                choice.label,
                choice.hint,
                choice.picked,
                palette,
            )
            .debug_selector(move || format!("new-bot-{}-{at}", which.key()))
            .on_click(cx.listener(move |this, _, _, cx| {
                pick(this, cx);
                if !multi {
                    this.open = None;
                }
                cx.notify();
            }))
        });
        let menu = menu_box(
            SharedString::from(format!("new-bot-{}-menu", which.key())),
            tokens::menu::MIN_WIDTH,
            palette,
        )
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.open = None;
            cx.notify();
        }))
        .children(rows);
        drop_layer(crate::motion::fade_in(
            menu,
            SharedString::from(format!("new-bot-{}-in", which.key())),
        ))
    }
}

/// The layer the window draws the New bot dialog on (`Workspace::render_new_bot`).
pub const DIALOG_PRIORITY: usize = 3;

/// A menu under its field, over everything, kept inside the window.
///
/// GPUI paints every deferred layer in one priority order, nested ones too, so a menu must not sit below the dialog's
/// own layer: at the usual menu priority (1) it was drawn under the dialog, and its rows took no clicks. On the
/// dialog's layer it comes after the dialog, which defers it while it draws, so it is drawn and hit on top.
pub(super) fn drop_layer(menu: impl IntoElement) -> impl IntoElement {
    div().absolute().bottom_0().left_0().child(
        deferred(
            anchored()
                .anchor(Anchor::TopLeft)
                .offset(point(px(0.), px(4.)))
                .snap_to_window_with_margin(px(12.))
                .child(v_flex().child(menu)),
        )
        .with_priority(DIALOG_PRIORITY),
    )
}
