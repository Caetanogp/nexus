//! What New session's drawing asks of the window that shows it. The app's `Workspace` implements [`NewSessionHost`]:
//! it owns the form and the one open menu. The screen's pieces in this crate draw on a `Context<H>` of that host, so
//! their clicks call back into it without the crate naming the app.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

use crate::form::CodeForm;

/// The window that shows New session.
pub trait NewSessionHost: Sized + 'static {
    /// New session's form: the picks the next session starts with.
    fn form(&self) -> &CodeForm;
    /// The form, to change a pick.
    fn form_mut(&mut self) -> &mut CodeForm;
    /// A New session menu's box, `width` wide: frosted over the screen's art, and closed by a click outside it.
    fn launch_box(&self, id: &'static str, width: f32, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div>;
    /// Close the open New session menu.
    fn close_launch_menu(&mut self, cx: &mut Context<Self>);
}
