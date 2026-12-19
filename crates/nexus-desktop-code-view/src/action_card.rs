//! Answers for confirmation and linked-session cards in the dock.

use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

/// The line a card shows after a click that went down before the card was on screen.
pub const MISSED: &str = "That click came before the card was on screen. Click again.";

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
    /// A single click went down before the card was armed and is held until its release.
    early: Rc<Cell<bool>>,
    /// That click was dropped: the card says to click again.
    missed: Rc<Cell<bool>>,
}

impl ActionCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            target: None,
            focus: cx.focus_handle(),
            state: Rc::new(Cell::new(AnswerState::Hidden)),
            rendered: Cell::new(false),
            pending: None,
            early: Rc::default(),
            missed: Rc::default(),
        }
    }

    pub fn prepare(&mut self, target: Option<ActionTarget>) {
        if self.target.as_deref() != target.as_ref() {
            self.target = target.map(Rc::new);
            self.pending = None;
            self.state = Rc::new(Cell::new(AnswerState::Hidden));
            self.missed.set(false);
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
        self.finish_with_focus(presenting, true, window, cx)
    }

    pub fn finish_with_focus(&mut self, presenting: bool, focus: bool, window: &mut Window, cx: &mut App) -> bool {
        if !self.rendered.take() {
            self.hide();
            return false;
        }
        if self.state.get() == AnswerState::Hidden {
            if focus {
                self.focus.focus(window, cx);
            }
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

    /// GPUI matches down and up on the same button. Keep the readiness at mouse-down as well. A single click that went
    /// down before the card was armed answers nothing, and the card says to click again (`missed`).
    pub fn bind(
        &self,
        button: Stateful<Div>,
        answer: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let pressed = self.state.clone();
        let released = pressed.clone();
        let (early, missed) = (self.early.clone(), self.missed.clone());
        let early_down = early.clone();
        button
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                let armed = matches!(pressed.get(), AnswerState::Ready | AnswerState::Pressed);
                early_down.set(!armed && event.click_count == 1);
                if armed {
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
                        if early.take() && click.up.click_count == 1 {
                            missed.set(true);
                            window.refresh();
                        }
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

    /// A click went down before the card was on screen and answered nothing.
    pub fn missed(&self) -> bool {
        self.missed.get()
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
        self.missed.set(false);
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
