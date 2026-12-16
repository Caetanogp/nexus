//! The composer's state, its view and how a window holds them. The view draws through a function its host hands it
//! (the app's `Workspace::render_composer`), so this crate names no window type.

use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// What the composer asks of its window. The composer's own keys and buttons say what the person wants with one of
/// these, and the Workspace does it (`on_composer_event`) once the composer's update has ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ComposerEvent {
    /// Enter, Send or a chat's Queue: send or queue as the open view does (`submit_now`). `now` is Ctrl+Enter or
    /// Cmd+Enter, which sends a chat's message at once.
    Send { now: bool },
    /// A running Code session's Send now (its bolt pill, Ctrl+Shift+Enter): into the turn under way (`send_now.rs`).
    SendNow,
    /// Stop the answer, the turn or the focused sub-agent.
    Stop,
    /// A row of the model panel: an agent and its model, for the open session or the new one.
    PickModel(crate::LaunchRow),
    /// "Auto · any agent": Gateway picks the agent, its model and who pays.
    PickAnyAgent,
    /// The text changed. The composer already drew itself again; the window keeps the draft and wakes a sleeping
    /// cloud machine.
    Edited,
}

/// What the composer holds: whether its text is empty and focused, the note over it, its measured layout, the
/// conversation it serves, its placeholder, the attaches still being read and the model panel it opens. It is an
/// entity of its own (`ComposerFrame::model`): it changes through `ComposerFrame::edit`, and a change that only the
/// composer shows notifies it alone, which draws the composer and not the window.
pub struct ComposerState {
    pub empty: bool,
    /// Whether the text box has focus.
    pub focused: bool,
    /// A line over the text: a failed send, a budget, a bad attachment, or what this build lacks.
    pub note: Option<SharedString>,
    /// How many passing notes it showed (`passing_note.rs`): a passing note goes only while it is the last one.
    pub passing: u64,
    pub layout: ComposerLayout,
    /// The one-line composer has stacked: its text wrapped, so the text takes the whole box and the buttons a row
    /// under it, until the text is empty again (`composer_parts::line_stacks`).
    pub stacked: bool,
    /// Which conversation the composer serves, by the times it changed hands (`reset_chat`): the id of the rows over
    /// its text, so each conversation's rows draw at rest when it opens and animate only for its own changes.
    pub owner: u64,
    /// The placeholder as last set, to set it only when it changes.
    pub placeholder: SharedString,
    /// How many attaches are still being read.
    pub attaching: usize,
    /// The model panel the composer's model chip opens (`model_menu.rs`).
    pub picker: crate::picker::ModelPicker,
    /// Whether the strip's where line names its machine (`where_fit.rs`).
    pub where_fit: nexus_desktop_ui::where_fit::WhereFit,
    /// Hears the text box: Enter sends, and a change says so.
    _text: Subscription,
}

impl EventEmitter<ComposerEvent> for ComposerState {}

impl ComposerState {
    fn new(
        text: &Entity<gpui_kit::component::input::TextareaState>,
        search: Entity<gpui_kit::component::input::InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Enter sends; Shift+Enter is a new line. A change draws the composer again, not the window.
        let text_events = cx.subscribe_in(
            text,
            window,
            |this, state, event: &gpui_kit::component::input::InputEvent, _, cx| {
                use gpui_kit::component::input::InputEvent;
                match event {
                    InputEvent::PressEnter {
                        shift: false,
                        secondary,
                    } => cx.emit(ComposerEvent::Send { now: *secondary }),
                    InputEvent::Change => {
                        this.empty = state.read(cx).value().trim().is_empty();
                        if this.empty {
                            this.stacked = false;
                        }
                        cx.notify();
                        cx.emit(ComposerEvent::Edited);
                    }
                    _ => {}
                }
            },
        );
        ComposerState {
            empty: true,
            focused: false,
            note: None,
            passing: 0,
            layout: ComposerLayout::default(),
            stacked: false,
            owner: 0,
            placeholder: crate::PLACEHOLDER.into(),
            attaching: 0,
            picker: crate::picker::ModelPicker::new(search),
            where_fit: Default::default(),
            _text: text_events,
        }
    }
}

/// The composer as the window holds it: its state, its view and its text box. `Workspace` has one, `composer`.
pub struct ComposerFrame {
    /// The one owner of the composer's state.
    pub model: Entity<ComposerState>,
    /// The composer, drawn as a view of its own: what changes only in it draws only it.
    pub view: Entity<ComposerView>,
    /// The text box. The composer's state hears it; the window reads and sets the text through it.
    pub text: Entity<gpui_kit::component::input::TextareaState>,
    /// The composer's height as it last drew, so the chat can draw it cached (`composer_cache.rs`).
    sizing: Rc<crate::cache::Sizing>,
    /// Its looping marks, which the chat's dock paints in a view of their own (`composer_marks.rs`).
    pub marks: Rc<nexus_desktop_ui::composer_marks::Marks>,
    pub marks_view: Entity<nexus_desktop_ui::composer_marks::MarksView>,
}

impl ComposerFrame {
    pub fn new<H: 'static>(
        host: &Entity<H>,
        draw: impl Fn(&mut H, &mut Window, &mut Context<H>) -> AnyElement + 'static,
        text: Entity<gpui_kit::component::input::TextareaState>,
        search: Entity<gpui_kit::component::input::InputState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let model = cx.new(|cx| ComposerState::new(&text, search, window, cx));
        let sizing = Rc::new(crate::cache::Sizing::default());
        let marks = Rc::new(nexus_desktop_ui::composer_marks::Marks::default());
        let marks_view = cx.new(|_| nexus_desktop_ui::composer_marks::MarksView::new(marks.clone()));
        let view = cx.new(|cx| ComposerView::new(host, &model, draw, sizing.clone(), marks.clone(), cx));
        ComposerFrame {
            model,
            view,
            text,
            sizing,
            marks,
            marks_view,
        }
    }

    /// The composer's state, to read.
    pub fn state<'a>(&self, cx: &'a App) -> &'a ComposerState {
        self.model.read(cx)
    }

    /// Change the composer's state. It draws again with the window; call `cx.notify()` on the context it gives to
    /// draw only the composer.
    pub fn edit<R>(
        &self,
        cx: &mut App,
        change: impl FnOnce(&mut ComposerState, &mut Context<ComposerState>) -> R,
    ) -> R {
        self.model.update(cx, change)
    }

    /// Show `note` over the text, or no note.
    pub fn set_note(&self, note: Option<SharedString>, cx: &mut App) {
        self.edit(cx, |composer, _| composer.note = note);
    }

    /// A handler that asks the window for `event`, for a button the composer draws.
    pub fn ask<E: 'static>(&self, event: ComposerEvent) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let model = self.model.downgrade();
        move |_, _, cx| {
            if let Err(error) = model.update(cx, |_, cx| cx.emit(event.clone())) {
                eprintln!("nexus-desktop-gpui: the composer had no window: {error}");
            }
        }
    }

    /// The composer where a view puts it.
    pub fn element(&self) -> AnyElement {
        crate::cache::PlainComposer::new(self.view.clone().into(), self.marks.clone()).into_any_element()
    }

    /// The composer where a view puts it, cached on a frame where it did not change (`composer_cache.rs`): a streamed
    /// token then draws the transcript and not the composer. Place `marks_element` beside it, after it.
    pub fn cached_element(&self) -> AnyElement {
        crate::cache::CachedComposer::new(self.view.clone().into(), self.sizing.clone(), self.marks.clone())
            .into_any_element()
    }

    /// The view that paints a cached composer's looping marks over it (`composer_marks.rs`). It takes no room.
    pub fn marks_element(&self) -> AnyElement {
        self.marks_view.clone().into_any_element()
    }
}

/// The composer's view: it draws the box, its rows, its toolbar and its menus with the `draw` its host gave it (the
/// Workspace's `render_composer`). Typing notifies the text box and the composer's state, so it draws this view and not
/// its host. It names no host type: the host is any entity, and `draw` reads it.
pub struct ComposerView {
    /// Draws the composer from its host's data, or nothing once the host is gone.
    draw: DrawComposer,
    /// Its height as it last drew (`composer_cache.rs`).
    sizing: Rc<crate::cache::Sizing>,
    /// Where it left its looping marks, when the chat's dock paints them (`composer_marks.rs`).
    marks: Rc<nexus_desktop_ui::composer_marks::Marks>,
    _state: Subscription,
    /// It draws from its host's data, and a cached composer draws again only when told: any change to the host tells
    /// it.
    _host_changed: Subscription,
}

/// How a composer view draws its contents from its host: `None` once the host is gone.
type DrawComposer = Box<dyn Fn(&mut Window, &mut App) -> Option<AnyElement>>;

impl ComposerView {
    /// The composer drawn by `draw` on `host`, again whenever `host` or `state` changes.
    pub fn new<H: 'static>(
        host: &Entity<H>,
        state: &Entity<ComposerState>,
        draw: impl Fn(&mut H, &mut Window, &mut Context<H>) -> AnyElement + 'static,
        sizing: Rc<crate::cache::Sizing>,
        marks: Rc<nexus_desktop_ui::composer_marks::Marks>,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = host.downgrade();
        ComposerView {
            draw: Box::new(move |window, cx| {
                let host = weak.upgrade()?;
                Some(host.update(cx, |host, cx| draw(host, window, cx)))
            }),
            sizing,
            marks,
            _state: cx.observe(state, |_, _, cx| cx.notify()),
            _host_changed: cx.observe(host, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.marks.begin();
        let Some(composer) = (self.draw)(window, cx) else {
            return div().into_any_element();
        };
        // Its height as drawn, for the next cached frame. Drawn cached at another height (its text wrapped to a new
        // width), it draws once more to fit.
        let sizing = self.sizing.clone();
        let view = cx.weak_entity();
        v_flex()
            .w_full()
            .child(composer)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        if sizing.measured(bounds.size.height) {
                            let view = view.clone();
                            cx.defer(move |cx| {
                                if let Err(error) = view.update(cx, |_, cx| cx.notify()) {
                                    eprintln!("nexus-desktop-gpui: the composer had no view to fit: {error}");
                                }
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }
}

/// Container breakpoints, based on this composer's measured width.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ComposerLayout {
    pub control_icons: bool,
    pub chat_icons: bool,
    pub wrap: bool,
    /// What the strip under the box shows at this width (`composer_strip.rs`).
    pub strip: crate::strip::StripTier,
}

impl ComposerLayout {
    pub fn at(width: Pixels) -> Self {
        Self {
            control_icons: width <= px(520.),
            chat_icons: width <= px(600.),
            wrap: width <= px(320.),
            strip: crate::strip::strip_tier(f32::from(width)),
        }
    }
}
