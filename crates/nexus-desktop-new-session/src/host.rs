//! What New session's drawing asks of the window that shows it. The app's `Workspace` implements [`NewSessionHost`]:
//! it owns the form and the one open menu. The screen's pieces in this crate draw on a `Context<H>` of that host, so
//! their clicks call back into it without the crate naming the app.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

use nexus_desktop_sidebar::project_groups::Section;

use crate::form::{CodeForm, LaunchRow};
use crate::machine_menu::MachinePick;
use crate::menu_side::MenuSide;
use crate::menus::LaunchMenu;
use crate::model_detail::DetailPick;
use crate::panel_state::PanelEvent;
use crate::workspace_menu::WorkspacePick;

/// What the model panel (`model_panel.rs`, `model_row.rs`, `model_detail.rs`) asks of the view that shows it: New
/// session, an open session's model chip, or a bot's.
pub trait ModelPanelHost: Sized + 'static {
    /// Close the model panel, on a click outside it.
    fn dismiss_model_panel(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// The model panel's cursor: the row its pane shows, and the one Enter uses. The pointer never moves it
    /// (`panel_state.rs`).
    fn picker_cursor(&self, cx: &App) -> usize;
    /// Something happened in the panel: run it through [`crate::panel_state::step`] and do what it says.
    fn panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>);
    /// A control in the model panel's detail pane picked `pick` for `row`.
    fn pick_detail(&mut self, row: LaunchRow, pick: DetailPick, cx: &mut Context<Self>);
}

/// The window that shows New session.
pub trait NewSessionHost: ModelPanelHost {
    /// New session's form: the picks the next session starts with.
    fn form(&self) -> &CodeForm;
    /// The form, to change a pick.
    fn form_mut(&mut self) -> &mut CodeForm;
    /// A New session menu's box, `width` wide: frosted over the screen's art, and closed by a click outside it.
    fn launch_box(&self, id: &'static str, width: f32, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div>;
    /// Close the open New session menu.
    fn close_launch_menu(&mut self, cx: &mut Context<Self>);
    /// The New session menu open now, if any.
    fn launch_menu(&self) -> Option<LaunchMenu>;
    /// Open `menu`, or close it when it is open.
    fn toggle_launch_menu(&mut self, menu: LaunchMenu, window: &mut Window, cx: &mut Context<Self>);
    /// Which side of its chip the open where-line menu takes (`menu_side.rs`).
    fn menu_side(&self) -> &MenuSide;
    /// The project's sections, for the section chip.
    fn sections(&self) -> &[Section];
    /// The section the new session goes in once it is made; `None` keeps it in its project.
    fn section_pending(&self) -> Option<&str>;
    /// The section menu's list scroll, shared with the session menu's Move to section page.
    fn section_scroll(&self) -> &ScrollHandle;
    /// File the new session in section `id`, or in none, and close the menu.
    fn pick_section(&mut self, id: Option<String>, cx: &mut Context<Self>);
    /// Start a new section for the new session, and close the menu.
    fn new_section(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Run the new session where `pick` says, or open Settings › Servers to add one, and close the menu.
    fn pick_machine(&mut self, pick: MachinePick, window: &mut Window, cx: &mut Context<Self>);
    /// Work where `pick` says. A worktree or a review keeps the menu open on its list; the project folder closes it.
    fn pick_workspace(&mut self, pick: WorkspacePick, window: &mut Window, cx: &mut Context<Self>);
    /// Start on Auto with any agent ("Auto · any agent").
    fn pick_any_agent(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Open every model, from the calm panel's "More models".
    fn browse_all_models(&mut self, cx: &mut Context<Self>);
    /// The body of the where line's `menu` (project, machine or workspace), for a line with no project when `plain`.
    fn launch_menu_body(&self, menu: LaunchMenu, plain: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement;
}
