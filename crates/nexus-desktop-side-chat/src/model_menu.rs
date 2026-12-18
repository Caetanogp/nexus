//! The side chat's model menu runs the model panel's state machine (`ui::panel_state`), as New session's panel does.
//! A click on a model uses it and keeps the menu open, so Reasoning under it can be set right after. A double click
//! uses it and closes. Esc goes back to the model in use, then closes. The menu has no arrow keys: only clicks, the
//! menu opening and the list changing move its cursor.
use super::*;
use crate::composer::Section;
use crate::ui::panel_state::{self, PanelEffect, PanelEvent, PanelView, Place};

/// The menu's places, Default first and then each model listed, and the place of the model in use (`None` uses
/// Default). A model in use that the list doesn't hold has no place.
pub(super) fn places(models: &[Model], in_use: Option<&str>) -> (Vec<Place>, Option<usize>) {
    let places = vec![Place::Model; models.len() + 1];
    let in_use = match in_use {
        None => Some(0),
        Some(id) => models.iter().position(|model| model.id == id).map(|ix| ix + 1),
    };
    (places, in_use)
}

/// The model at place `ix`: `Some(None)` is Default.
fn model_at(models: &[Model], ix: usize) -> Option<Option<String>> {
    match ix {
        0 => Some(None),
        ix => models.get(ix - 1).map(|model| Some(model.id.clone())),
    }
}

impl SideChat {
    /// The machine's step for `event` on the menu as it lists now: the cursor moves, and the effect comes back.
    fn step_model_menu(&mut self, event: PanelEvent) -> Option<PanelEffect> {
        let selected = self.picker_values().model;
        let (places, in_use) = places(&self.models, selected.as_deref());
        let (cursor, effect) = panel_state::step(
            self.model_cursor,
            event,
            PanelView {
                places: &places,
                in_use,
            },
        );
        self.model_cursor = cursor;
        effect
    }

    /// The menu lists other models now (the catalog loaded): its cursor goes back to the model in use.
    pub(super) fn model_list_changed(&mut self) {
        if self.settings == Some(Section::Model) {
            self.step_model_menu(PanelEvent::Searched);
        }
    }

    /// Something happened in the model menu: step the machine and do what it says. Returns the effect, so Esc can
    /// tell whether it closed the menu.
    pub(super) fn model_event(
        &mut self,
        event: PanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PanelEffect> {
        let effect = self.step_model_menu(event);
        match effect {
            Some(PanelEffect::Use(ix)) => self.use_model_at(ix, window, cx),
            Some(PanelEffect::UseAndClose(ix)) => {
                self.use_model_at(ix, window, cx);
                self.settings = None;
            }
            Some(PanelEffect::Close) => self.settings = None,
            // The menu lists no agent that can't run and no "More models".
            Some(PanelEffect::Fix(_) | PanelEffect::Browse) | None => {}
        }
        cx.notify();
        effect
    }

    fn use_model_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(model) = model_at(&self.models, ix) {
            self.pick_model(model.as_deref(), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            name: id.into(),
            efforts: vec![],
            synthetic_default: false,
            resolved_id: None,
            fast: false,
        }
    }

    #[test]
    fn the_menu_places_default_first_and_finds_the_model_in_use() {
        let models = [model("a"), model("b")];
        assert_eq!(places(&models, None), (vec![Place::Model; 3], Some(0)));
        assert_eq!(places(&models, Some("b")).1, Some(2));
        assert_eq!(places(&models, Some("gone")).1, None, "a model the list doesn't hold");
        assert_eq!(model_at(&models, 0), Some(None));
        assert_eq!(model_at(&models, 2), Some(Some("b".into())));
        assert_eq!(model_at(&models, 3), None);
    }
}
