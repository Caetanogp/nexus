//! Answers for confirmation and linked-session cards in the dock.

use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

/// The session and request shown together on a confirmation card.
#[derive(Clone, PartialEq, Eq)]
pub struct ActionTarget {
    pub session: String,
    pub request: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnswerState {
    AwaitingFrame,
    Ready,
    Pressed,
    Hidden,
}

/// The card's state: the request it shows, its focus, and whether an answer is on its way.
pub struct ActionCard {
    /// A new handle for each change, even when a previous request returns.
    pub target: Option<Rc<ActionTarget>>,
    pub focus: FocusHandle,
    state: Rc<Cell<AnswerState>>,
    rendered: Cell<bool>,
    pending: Option<Rc<ActionTarget>>,
}

impl ActionCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            target: None,
            focus: cx.focus_handle(),
            state: Rc::new(Cell::new(AnswerState::Hidden)),
            rendered: Cell::new(false),
            pending: None,
        }
    }

    pub fn prepare(&mut self, target: Option<ActionTarget>) {
        if self.target.as_deref() != target.as_ref() {
            self.target = target.map(Rc::new);
            self.pending = None;
            self.state = Rc::new(Cell::new(AnswerState::Hidden));
        }
    }

    pub fn render_target(&self, request: &str) -> Option<&Rc<ActionTarget>> {
        let target = self.target.as_ref().filter(|target| target.request == request)?;
        self.rendered.set(true);
        Some(target)
    }

    /// Retire input handlers when another view covers this card. A pending call still belongs to the request.
    pub fn hide(&mut self) {
        if self.state.get() != AnswerState::Hidden {
            self.state = Rc::new(Cell::new(AnswerState::Hidden));
            self.target = self.target.as_deref().cloned().map(Rc::new);
        }
    }

    pub fn finish(&mut self, presenting: bool, window: &mut Window, cx: &mut App) -> bool {
        if !self.rendered.take() {
            self.hide();
            return false;
        }
        if self.state.get() == AnswerState::Hidden {
            self.focus.focus(window, cx);
            self.state.set(AnswerState::AwaitingFrame);
            if !presenting {
                // A draw inside key dispatch does not present. Request a native draw to arm this card.
                window.on_next_frame(|window, _| window.refresh());
            }
        }
        if presenting && self.state.get() == AnswerState::AwaitingFrame {
            self.state.set(AnswerState::Ready);
        }
        true
    }

    /// GPUI matches down and up on the same button. Keep the readiness at mouse-down as well.
    pub fn bind(
        &self,
        button: Stateful<Div>,
        answer: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let pressed = self.state.clone();
        let released = pressed.clone();
        button
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                if matches!(pressed.get(), AnswerState::Ready | AnswerState::Pressed) {
                    pressed.set(if event.click_count == 1 {
                        AnswerState::Pressed
                    } else {
                        AnswerState::Ready
                    });
                }
            })
            .on_click(move |event, window, cx| {
                if let ClickEvent::Mouse(click) = event {
                    if released.get() != AnswerState::Pressed {
                        return;
                    }
                    released.set(AnswerState::Ready);
                    if click.down.click_count != 1 || click.up.click_count != 1 {
                        return;
                    }
                }
                answer(event, window, cx);
            })
    }

    pub fn shows(&self, target: &Rc<ActionTarget>) -> bool {
        self.target.as_ref().is_some_and(|current| Rc::ptr_eq(current, target))
    }

    pub fn sending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn send(&mut self, target: &Rc<ActionTarget>) -> bool {
        if self.sending()
            || !self.shows(target)
            || !matches!(self.state.get(), AnswerState::Ready | AnswerState::Pressed)
        {
            return false;
        }
        self.pending = Some(target.clone());
        self.state.set(AnswerState::Ready);
        true
    }

    pub fn sent(&mut self, target: &Rc<ActionTarget>) -> bool {
        if !self.pending.as_ref().is_some_and(|pending| Rc::ptr_eq(pending, target)) {
            return false;
        }
        self.pending = None;
        true
    }
}
