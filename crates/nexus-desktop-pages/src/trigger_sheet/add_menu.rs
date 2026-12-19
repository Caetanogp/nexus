//! The "+ Add" button of "When it runs" and its menu: one row per kind the Add menu offers, with its icon, label and a
//! faint detail. New bot and a bot's Overview both show it; each keeps whether the menu is open and opens the trigger
//! form for the kind picked ([`AddsTriggers`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bots_triggers::AddKind;
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box, menu_item_hover};

use crate::bot_new::select::drop_layer;
use crate::palette::Palette;
use crate::{tokens, ui};

/// The icon a kind of trigger shows, in its row, in the Add menu and in the form's head.
pub(crate) fn kind_icon(kind: AddKind) -> Lucide {
    match kind {
        AddKind::Schedule => Lucide::Clock,
        AddKind::Github => Lucide::GitPullRequest,
        AddKind::Slack => Lucide::Hash,
        // No Linear mark in the icon set: the same fallback a Linear row shows.
        AddKind::Linear => Lucide::Zap,
    }
}

/// A view that shows the Add menu.
pub(crate) trait AddsTriggers: Sized + 'static {
    /// Its element ids start with this, such as `new-bot`.
    fn add_prefix(&self) -> &'static str;
    fn add_menu_open(&self) -> bool;
    fn set_add_menu(&mut self, open: bool, cx: &mut Context<Self>);
    /// A kind was picked: open its form, empty.
    fn add_kind(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>);
}

/// "+ Add", with its menu under it while open, right-aligned so it opens into the form rather than past its edge.
pub(crate) fn add_button<V: AddsTriggers>(view: &V, palette: Palette, cx: &mut Context<V>) -> Div {
    let prefix = view.add_prefix();
    let open = view.add_menu_open();
    let id = format!("{prefix}-add-trigger");
    let selector = id.clone();
    let add = ui::focusable(
        h_flex()
            .id(SharedString::from(id))
            .debug_selector(move || selector.clone())
            .flex_none()
            .h(px(ui::CONTROL_HEIGHT))
            .px(px(8.))
            .gap(px(4.))
            .rounded(px(tokens::radius::CONTROL))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.strong))
            .child(ui::icon(Lucide::Plus, palette.muted))
            .child("Add"),
        palette,
    )
    .menu_trigger(
        open,
        cx,
        |this: &V| this.add_menu_open(),
        |this, _, cx| {
            let open = !this.add_menu_open();
            this.set_add_menu(open, cx);
        },
    );
    div()
        .relative()
        .child(add)
        .when(open, |anchor| anchor.child(render_menu(prefix, palette, cx)))
}

fn render_menu<V: AddsTriggers>(prefix: &'static str, palette: Palette, cx: &mut Context<V>) -> impl IntoElement {
    let rows = AddKind::ALL.into_iter().map(|kind| {
        let id = format!("{prefix}-add-{}", kind.label());
        let selector = id.clone();
        h_flex()
            .id(SharedString::from(id))
            .debug_selector(move || selector.clone())
            .h(px(tokens::ROW_HEIGHT))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(tokens::ROW_RADIUS))
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .child(ui::icon(kind_icon(kind), palette.icon))
            .child(div().text_size(px(13.5)).child(kind.label()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(kind.detail()),
            )
            .on_click(cx.listener(move |this: &mut V, _, window, cx| this.add_kind(kind, window, cx)))
    });
    let menu = menu_box(SharedString::from(format!("{prefix}-add-menu")), 320., palette)
        .on_mouse_down_out(cx.listener(|this: &mut V, _, _, cx| {
            if this.add_menu_open() {
                this.set_add_menu(false, cx);
            }
        }))
        .children(rows);
    div()
        .absolute()
        .bottom_0()
        .right_0()
        .child(drop_layer(crate::motion::fade_in(
            menu,
            SharedString::from(format!("{prefix}-add-menu-in")),
        )))
}
