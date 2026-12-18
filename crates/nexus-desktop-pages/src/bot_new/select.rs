//! The selects of New bot and of the trigger form ([`crate::trigger_sheet`]): a 32px field that names the choice, and
//! its menu under it. One menu is open at a time; a press outside it, Esc, or a pick in a single-choice menu closes it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box};

use super::NewBotForm;
use crate::palette::Palette;
use crate::{tokens, ui};

/// Which of New bot's selects has its menu open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Select {
    Agent,
    Model,
    WorksIn,
    Audience,
}

impl Selects for NewBotForm {
    type Which = Select;

    fn select_key(which: Select) -> &'static str {
        match which {
            Select::Agent => "agent",
            Select::Model => "model",
            Select::WorksIn => "works-in",
            Select::Audience => "audience",
        }
    }

    fn select_prefix(&self) -> &'static str {
        "new-bot"
    }

    fn open_select(&self) -> Option<Select> {
        self.open
    }

    fn set_open_select(&mut self, which: Option<Select>) {
        self.open = which;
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
pub(crate) struct Choice<V> {
    pub label: SharedString,
    pub hint: Option<SharedString>,
    pub picked: bool,
    pub pick: Box<dyn Fn(&mut V, &mut Context<V>)>,
}

/// A view with selects: which one's menu is open (one at a time), and how their element ids start.
pub(crate) trait Selects: Sized + 'static {
    type Which: Copy + PartialEq + 'static;

    /// The select's part of its element ids, such as `repos`.
    fn select_key(which: Self::Which) -> &'static str;
    /// The view's part of its selects' element ids, such as `new-bot`.
    fn select_prefix(&self) -> &'static str;
    fn open_select(&self) -> Option<Self::Which>;
    fn set_open_select(&mut self, which: Option<Self::Which>);

    /// The select `which`: the field showing `label`, and its menu of `choices` while open. `multi` keeps the menu
    /// open after a pick, as Works in does.
    fn render_select(
        &self,
        which: Self::Which,
        label: impl Into<SharedString>,
        choices: Vec<Choice<Self>>,
        multi: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.open_select() == Some(which);
        let id = format!("{}-{}", self.select_prefix(), Self::select_key(which));
        let field = field_frame(h_flex(), palette)
            .w_full()
            .px(px(10.))
            .gap(px(6.))
            .text_size(px(13.))
            .bg(palette.hover)
            .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
            .child(ui::icon(Lucide::ChevronDown, palette.faint));
        let selector = id.clone();
        let field = ui::focusable(
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || selector.clone())
                .cursor_pointer()
                .child(field),
            palette,
        )
        .menu_trigger(
            open,
            cx,
            move |this: &Self| this.open_select() == Some(which),
            move |this, _, cx| {
                let next = if this.open_select() == Some(which) {
                    None
                } else {
                    Some(which)
                };
                this.set_open_select(next);
                cx.notify();
            },
        );
        let menu = open.then(|| render_choices(id, choices, multi, palette, cx));
        div().relative().w_full().child(field).children(menu)
    }
}

fn render_choices<V: Selects>(
    id: String,
    choices: Vec<Choice<V>>,
    multi: bool,
    palette: Palette,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let rows = choices.into_iter().enumerate().map(|(at, choice)| {
        let pick = choice.pick;
        let row = format!("{id}-{at}");
        let selector = row.clone();
        nexus_desktop_ui::menu::menu_row(
            SharedString::from(row),
            choice.label,
            choice.hint,
            choice.picked,
            palette,
        )
        .debug_selector(move || selector.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            pick(this, cx);
            if !multi {
                this.set_open_select(None);
            }
            cx.notify();
        }))
    });
    let menu = menu_box(
        SharedString::from(format!("{id}-menu")),
        tokens::menu::MIN_WIDTH,
        palette,
    )
    .on_mouse_down_out(cx.listener(|this: &mut V, _, _, cx| {
        this.set_open_select(None);
        cx.notify();
    }))
    .children(rows);
    drop_layer(crate::motion::fade_in(menu, SharedString::from(format!("{id}-in"))))
}

/// The layer the window draws the New bot dialog on (`Workspace::render_new_bot`).
pub const DIALOG_PRIORITY: usize = 3;

/// A menu under its field, over everything, kept inside the window.
///
/// GPUI paints every deferred layer in one priority order, nested ones too, so a menu must not sit below the dialog's
/// own layer: at the usual menu priority (1) it was drawn under the dialog, and its rows took no clicks. On the
/// dialog's layer it comes after the dialog, which defers it while it draws, so it is drawn and hit on top. A menu on a
/// page (the bot's Overview) takes the same layer: nothing there draws above it.
pub(crate) fn drop_layer(menu: impl IntoElement) -> impl IntoElement {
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
