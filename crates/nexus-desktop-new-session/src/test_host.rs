//! A stand-in window for this crate's drawing tests: it holds what [`NewSessionHost`] asks for and counts the calls.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sidebar::project_groups::Section;
use nexus_desktop_ui::palette::{Palette, ThemeChoice};

use crate::form::{CodeForm, LaunchRow};
use crate::host::{ModelPanelHost, NewSessionHost};
use crate::machine_menu::MachinePick;
use crate::menu_side::MenuSide;
use crate::menus::LaunchMenu;
use crate::model_detail::DetailPick;
use crate::workspace_menu::WorkspacePick;

/// What a test's window shows: one piece of New session, drawn through the host.
pub type Shows = fn(&FakeHost, &mut Context<FakeHost>) -> AnyElement;

#[derive(Default)]
pub struct FakeHost {
    pub shows: Option<Shows>,
    pub form: CodeForm,
    pub open: Option<LaunchMenu>,
    pub side: MenuSide,
    pub sections: Vec<Section>,
    pub pending: Option<String>,
    pub scroll: ScrollHandle,
    pub closed: usize,
    pub new_sections: usize,
    pub machine_picks: Vec<MachinePick>,
    pub workspace_picks: Vec<WorkspacePick>,
    pub dismissed: usize,
    pub cursor: usize,
    pub any_agent: usize,
    pub browsed: usize,
    pub picked_models: Vec<LaunchRow>,
    pub detail_picks: Vec<(LaunchRow, DetailPick)>,
}

impl Render for FakeHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let piece = self.shows.map(|shows| shows(self, cx));
        div().size_full().children(piece)
    }
}

impl FakeHost {
    /// A window that shows `shows`.
    pub fn showing(shows: Shows) -> Self {
        Self {
            shows: Some(shows),
            ..Self::default()
        }
    }

    pub fn palette() -> Palette {
        Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark)
    }
}

impl ModelPanelHost for FakeHost {
    fn dismiss_model_panel(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.dismissed += 1;
    }

    fn picker_cursor(&self, _: &App) -> usize {
        self.cursor
    }

    fn hover_panel_row(&mut self, ix: usize, _: &mut Context<Self>) {
        self.cursor = ix;
    }

    fn pick_panel_model(&mut self, row: LaunchRow, _: &mut Window, _: &mut Context<Self>) {
        self.picked_models.push(row);
    }

    fn pick_detail(&mut self, row: LaunchRow, pick: DetailPick, _: &mut Context<Self>) {
        self.detail_picks.push((row, pick));
    }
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
        self.open = None;
        self.closed += 1;
    }

    fn launch_menu(&self) -> Option<LaunchMenu> {
        self.open
    }

    fn toggle_launch_menu(&mut self, menu: LaunchMenu, _: &mut Window, _: &mut Context<Self>) {
        self.open = if self.open == Some(menu) { None } else { Some(menu) };
    }

    fn menu_side(&self) -> &MenuSide {
        &self.side
    }

    fn sections(&self) -> &[Section] {
        &self.sections
    }

    fn section_pending(&self) -> Option<&str> {
        self.pending.as_deref()
    }

    fn section_scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn pick_section(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.pending = id;
        self.close_launch_menu(cx);
    }

    fn new_section(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.new_sections += 1;
        self.close_launch_menu(cx);
    }

    fn pick_machine(&mut self, pick: MachinePick, _: &mut Window, cx: &mut Context<Self>) {
        self.machine_picks.push(pick);
        self.close_launch_menu(cx);
    }

    fn pick_workspace(&mut self, pick: WorkspacePick, _: &mut Window, _: &mut Context<Self>) {
        self.workspace_picks.push(pick);
    }

    fn pick_any_agent(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.any_agent += 1;
    }

    fn browse_all_models(&mut self, _: &mut Context<Self>) {
        self.browsed += 1;
    }

    fn launch_menu_body(&self, menu: LaunchMenu, _: bool, _: Palette, _: &mut Context<Self>) -> AnyElement {
        let id = format!("body-{menu:?}");
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .size(px(40.))
            .into_any_element()
    }
}
