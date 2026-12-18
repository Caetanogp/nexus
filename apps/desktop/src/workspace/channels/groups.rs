//! Personal organization for the Board sidebar. Channel membership, names,
//! history and permissions still come exclusively from the Board directory.
use super::{Channels, Context, Entity, InputEvent, Session, Subscription, Window};
use crate::i18n::tr;
use gpui_kit::{FocusHandle, Pixels, Point, component::input::InputState, prelude::*};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct Group {
    pub name: String,
    pub paths: BTreeSet<String>,
    pub folded: bool,
}

pub(super) struct Editor {
    pub target: Option<usize>,
    pub order: Option<usize>,
    pub name: Entity<InputState>,
    pub selected: BTreeSet<String>,
    pub position: Point<Pixels>,
    pub error: Option<gpui_kit::SharedString>,
    return_focus: Option<FocusHandle>,
    _input: Subscription,
}

#[derive(Default)]
pub(super) struct Groups {
    pub items: Vec<Group>,
    pub editor: Option<Editor>,
    key: Option<String>,
}

impl Groups {
    pub(super) fn load(session: Option<&Session>) -> Self {
        Self::for_key(session.map(|s| s.intro_key.clone()))
    }

    fn for_key(key: Option<String>) -> Self {
        let mut items: Vec<Group> = key
            .as_deref()
            .and_then(crate::paths::board_groups)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        // Invalid local settings cannot hide a channel or duplicate its navigation target.
        let mut used = BTreeSet::new();
        let mut paths = BTreeSet::new();
        items.retain_mut(|g| {
            g.name = g.name.trim().to_string();
            if g.name.is_empty() || !used.insert(g.name.to_lowercase()) {
                return false;
            }
            g.paths
                .retain(|path| !path.starts_with("dm/") && paths.insert(path.clone()));
            true
        });
        Self {
            items,
            key,
            editor: None,
        }
    }

    fn save(&self) {
        if let Some(key) = self.key.as_deref()
            && let Ok(value) = serde_json::to_value(&self.items)
        {
            crate::paths::save_board_groups(key, value);
        }
    }

    pub(super) fn index(&self, path: &str) -> Option<usize> {
        self.items.iter().position(|g| g.paths.contains(path))
    }

    fn apply(
        &mut self,
        at: Option<usize>,
        name: &str,
        mut selected: BTreeSet<String>,
    ) -> Result<(), gpui_kit::SharedString> {
        let name = name.trim();
        if name.is_empty() {
            return Err(tr("Enter a group name."));
        }
        if name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(tr("Use up to 40 characters."));
        }
        if at.is_some_and(|i| i >= self.items.len()) {
            return Err(tr("This group is no longer available."));
        }
        if self
            .items
            .iter()
            .enumerate()
            .any(|(i, g)| Some(i) != at && g.name.to_lowercase() == name.to_lowercase())
        {
            return Err(tr("That group name is already in use."));
        }
        selected.retain(|path| !path.starts_with("dm/"));
        for group in &mut self.items {
            group.paths.retain(|path| !selected.contains(path));
        }
        if let Some(i) = at {
            self.items[i].name = name.to_string();
            self.items[i].paths = selected;
        } else {
            self.items.push(Group {
                name: name.to_string(),
                paths: selected,
                folded: false,
            });
        }
        self.save();
        Ok(())
    }

    fn assign(&mut self, path: &str, at: Option<usize>) {
        if path.starts_with("dm/") || at.is_some_and(|i| i >= self.items.len()) || self.index(path) == at {
            return;
        }
        for g in &mut self.items {
            g.paths.remove(path);
        }
        if let Some(i) = at {
            self.items[i].paths.insert(path.to_owned());
        }
        self.save();
    }

    pub(super) fn toggle(&mut self, index: usize) {
        if let Some(group) = self.items.get_mut(index) {
            group.folded = !group.folded;
            self.save();
        }
    }

    pub(super) fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
            self.save();
        }
    }

    pub(super) fn move_group(&mut self, index: usize, to: usize) {
        if index < self.items.len() && to < self.items.len() && index != to {
            let group = self.items.remove(index);
            self.items.insert(to, group);
            self.save();
        }
    }
}

impl Channels {
    pub(super) fn editable_channel(&self, path: &str) -> bool {
        !path.starts_with("dm/") && self.directory.room(path).is_none()
    }

    pub(super) fn assign_group(&mut self, path: &str, to: Option<usize>, cx: &mut Context<Self>) {
        if self.editable_channel(path) && self.directory.channels.iter().any(|c| c.path == path) {
            self.groups.assign(path, to);
            cx.notify();
        }
    }

    pub(super) fn edit_group(
        &mut self,
        target: Option<usize>,
        seed: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = target.and_then(|i| self.groups.items.get(i));
        let current = group.map(|g| g.name.clone()).unwrap_or_default();
        let mut selected = group.map(|g| g.paths.clone()).unwrap_or_default();
        if let Some(path) = seed
            && self.editable_channel(&path)
        {
            selected.insert(path);
        }
        let name = cx.new(|cx| InputState::new(w, cx).placeholder(tr("Group name")));
        name.update(cx, |input, cx| {
            input.set_value(current.clone(), w, cx);
            input.set_selected_range(0..current.len(), cx);
        });
        let input = cx.subscribe_in(&name, w, |this, _, event: &InputEvent, w, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.save_group(w, cx),
            InputEvent::Change => {
                if let Some(edit) = &mut this.groups.editor {
                    edit.error = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        self.groups.editor = Some(Editor {
            target,
            order: target,
            name: name.clone(),
            selected,
            position: w.mouse_position(),
            error: None,
            return_focus: w.focused(cx),
            _input: input,
        });
        name.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub(super) fn save_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.groups.editor.as_ref() else {
            return;
        };
        let name = edit.name.read(cx).value();
        let (target, order) = (edit.target, edit.order);
        let result = self.groups.apply(target, &name, edit.selected.clone());
        if let Err(error) = result {
            if let Some(edit) = &mut self.groups.editor {
                edit.error = Some(error);
                edit.name.update(cx, |input, cx| input.focus(w, cx));
            }
            cx.notify();
            return;
        }
        if let Some((from, to)) = target.zip(order) {
            self.groups.move_group(from, to);
        }
        self.folded.remove("Channels");
        self.close_group_editor(w, cx);
    }

    pub(super) fn close_group_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.groups.editor.take().and_then(|edit| edit.return_focus) {
            w.focus(&focus, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Groups};

    #[test]
    fn edits_are_personal_and_never_duplicate_or_remove_channels() {
        let _settings = crate::paths::IsolatedAppSettings::new();
        let load = || Groups::for_key(Some("org-a ana".into()));
        let mut groups = load();
        groups
            .apply(
                None,
                "  Engineering  ",
                BTreeSet::from(["help".into(), "qa".into(), "dm/private".into()]),
            )
            .expect("create Engineering");
        assert!(groups.apply(None, "engineering", BTreeSet::new()).is_err());
        assert!(groups.apply(None, "  ", BTreeSet::new()).is_err());
        assert_eq!(groups.items[0].name, "Engineering");
        assert_eq!(groups.index("dm/private"), None);
        groups
            .apply(None, "Release", BTreeSet::from(["qa".into(), "releases".into()]))
            .expect("move QA into Release");
        assert_eq!(groups.items[0].paths.len(), 1);
        groups.assign("help", Some(1));
        groups.assign("qa", None);
        groups.toggle(1);
        groups.move_group(1, 0);
        groups
            .apply(Some(0), "Shipping", BTreeSet::from(["releases".into(), "help".into()]))
            .expect("rename the first group");
        let mut restored = load();
        assert!(restored.items[0].folded);
        assert_eq!(restored.items[0].name, "Shipping");
        assert_eq!(restored.index("help"), Some(0));
        assert_eq!(restored.index("qa"), None);
        assert!(Groups::for_key(Some("org-a mika".into())).items.is_empty());
        assert!(Groups::for_key(Some("org-b ana".into())).items.is_empty());
        restored.remove(0);
        assert_eq!(load().index("help"), None);
        assert_eq!(load().items.len(), 1);
    }
}
