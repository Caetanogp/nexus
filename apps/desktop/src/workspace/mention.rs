//! The "@" and "#" menus' window side: reading the composer on screen, opening the menu and putting a pick in place.
//! The menu's state, ranking and rows are the composer crate's (`nexus_desktop_composer::mention`).

use gpui_kit::*;

use std::path::PathBuf;
use std::sync::Arc;

use super::super::{View, Workspace};
use super::{MenuLook, render_menu};
use crate::code::{CodeSession, Status};
use crate::palette::Palette;
pub(in crate::workspace) use nexus_desktop_composer::mention::*;

impl Workspace {
    /// The folder of the session `id`, read from the store.
    pub(in crate::workspace) fn session_folder(&self, id: &str) -> Option<PathBuf> {
        self.code.as_ref()?.folder(id).ok().map(|folder| folder.path)
    }

    /// The sessions "@" may name: every project's, each with its project's name.
    pub(in crate::workspace) fn mention_sessions(&self) -> Vec<(&CodeSession, &str)> {
        self.projects
            .iter()
            .flat_map(|project| project.sessions.iter().map(|session| (session, project.name.as_str())))
            .collect()
    }

    /// A mentioned session's state and project, for its pill.
    pub(in crate::workspace) fn mention_status(&self, id: &str) -> Option<(Status, String)> {
        self.projects.iter().find_map(|project| {
            let session = project.sessions.iter().find(|session| session.id == id)?;
            Some((session.status, project.name.clone()))
        })
    }

    /// Open what a clicked pill names: the session, the file in Files, or the Files tool for a folder.
    pub(in crate::workspace) fn open_mention(
        &mut self,
        mentioned: &pills::Mentioned,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match mentioned {
            pills::Mentioned::Session(id) => self.open_code(id, window, cx),
            pills::Mentioned::File(path) => self.open_in_files(path.clone(), None, window, cx),
            pills::Mentioned::Folder(_) => self.pick_tool(super::super::side_pane::Tool::Files, window, cx),
        }
    }

    /// A composer text box that draws its mentions as pills: hovered, a pill says what it names; clicked, it opens it.
    pub(in crate::workspace) fn pill_textarea(
        textarea: gpui_kit::component::input::Textarea,
        workspace: WeakEntity<Workspace>,
    ) -> gpui_kit::component::input::Textarea {
        let read = workspace.clone();
        textarea
            .token(move |context, _, cx| {
                let read = read.clone();
                pills::pill(
                    context,
                    move |id, cx| read.upgrade().and_then(|this| this.read(cx).mention_status(id)),
                    cx,
                )
            })
            .on_token_click(move |event, window, cx| {
                let Some(mentioned) = pills::Mentioned::of(event.token()) else {
                    return;
                };
                let _ = workspace.update(cx, |this, cx| this.open_mention(&mentioned, window, cx));
            })
    }

    /// The folder whose files and pull requests the composer on screen mentions: the open session's, or the new
    /// session's project. None for a session still being made, or no project.
    fn mention_folder(&self) -> Option<PathBuf> {
        let key = match &self.view {
            View::Code(view) if !view.is_draft() => format!("t:{}", view.id),
            View::NewCode => format!("p:{}", self.code_form.project.as_deref()?),
            _ => return None,
        };
        self.slash.mention.folder_for(key, |key| match key.split_at(2) {
            ("t:", id) => self.session_folder(id),
            (_, id) => self.code.as_ref()?.project_folder(id).ok(),
        })
    }

    /// The menu's query and rows while it is open: a Code composer, focused, the slash menu closed, an "@" or "#" word
    /// at the caret, not dismissed, with something to list.
    pub(in crate::workspace) fn mention_matches(&self, cx: &App) -> Option<(MentionQuery, Arc<Vec<Choice>>)> {
        if !self.composer.state(cx).focused
            || !matches!(self.view, View::Code(_) | View::NewCode)
            || self.slash_matches(cx).is_some()
        {
            return None;
        }
        let composer = self.composer.text.read(cx);
        let self_id = match &self.view {
            View::Code(view) => Some(view.id.as_str()),
            _ => None,
        };
        self.slash.mention.matches(
            &composer.value(),
            composer.cursor(),
            !composer.selected_range().is_empty(),
            || self.mention_folder(),
            || self.mention_sessions(),
            self_id,
        )
    }

    fn load_wanted(&self, cx: &mut Context<Self>) {
        self.slash
            .mention
            .load_wanted(cx, |this: &Workspace| &this.slash.mention);
    }

    /// Up or Down while the menu is open: the next pick, wrapping. False when it is closed.
    pub(in crate::workspace) fn mention_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some((at, rows)) = self.mention_matches(cx) else {
            return false;
        };
        self.slash.mention.step(at, &rows, down);
        cx.notify();
        true
    }

    /// Esc while the menu is open: it closes for this text.
    pub(in crate::workspace) fn mention_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mention_matches(cx).is_none() {
            return false;
        }
        self.slash
            .mention
            .dismiss(self.composer.text.read(cx).value().to_string());
        cx.notify();
        true
    }

    /// Enter (`tab` false) or Tab while the menu is open: the highlighted row goes in the message, or Tab opens the
    /// highlighted folder. False when the menu is closed or shows no pick, so the key keeps its meaning.
    pub(in crate::workspace) fn mention_pick_active(
        &mut self,
        tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((at, rows)) = self.mention_matches(cx) else {
            return false;
        };
        let Some(pick) = self.slash.mention.pick_active(&at, &rows, tab) else {
            return false;
        };
        self.mention_pick(&at, &pick, window, cx);
        true
    }

    /// Put `pick` in place of the mention `at` (`put_pick`).
    fn mention_pick(&mut self, at: &MentionQuery, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        put_pick(&self.composer.text, at, pick, window, cx);
        self.composer.edit(cx, |composer, _| composer.empty = false);
        self.slash.mention.picked();
        cx.notify();
    }

    /// The menu, as the slash menu's: a group header over each group, then a glyph, the name, the dimmed hint and the
    /// end mark, and a footer that names the keys.
    pub(in crate::workspace) fn render_mention_menu(
        &self,
        below: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.mention_matches(cx);
        self.load_wanted(cx);
        let shown = open
            .as_ref()
            .map(|(at, rows)| (menu_rows(rows, &at.query), self.slash.mention.active_for(at, rows)));
        // A closed menu leaves with the rows it showed last (`motion::presence_of`); it takes no picks then.
        let (phase, (menu_rows, active)) = crate::motion::presence_of("mention-menu", shown, cx)?;
        Some(render_menu(
            "mention-menu",
            self.slash.mention.scroll(),
            menu_rows,
            active,
            below,
            phase,
            palette,
            MenuLook::MENTION,
            move |this: &mut Workspace, ix, window, cx| {
                if let Some((at, picks)) = &open
                    && let Some(pick) = picks.get(ix).and_then(|choice| pick_of(choice, false))
                {
                    this.mention_pick(at, &pick, window, cx);
                }
            },
            cx,
        ))
    }
}
