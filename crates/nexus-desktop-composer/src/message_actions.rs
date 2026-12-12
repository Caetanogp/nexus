//! A message's hover footer fades in and out as one: its time, the receipt's words, the model and cost line and its
//! actions all follow one `Frame`, so no part shows or hides before the rest. The actions then release their space
//! beside the timestamp.
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

const ENTER: Duration = nexus_desktop_ui::motion::UI;
const EXIT: Duration = nexus_desktop_ui::motion::UI_EXIT;

#[derive(Default)]
pub struct Motion {
    shown: bool,
    epoch: usize,
    step: Option<Frame>,
}

#[derive(Clone, Copy)]
pub struct Frame {
    from: f32,
    shown: bool,
    at: Instant,
    epoch: usize,
}

impl Frame {
    fn duration(self) -> Duration {
        if self.shown { ENTER } else { EXIT }
    }

    fn opacity(self, now: Instant) -> f32 {
        let time = now.saturating_duration_since(self.at).as_secs_f32() / self.duration().as_secs_f32();
        let progress = if self.shown {
            nexus_desktop_ui::motion::ease_out(time)
        } else {
            nexus_desktop_ui::motion::cubic_bezier(0.4, 0., 1., 1., time)
        };
        self.from + (f32::from(self.shown) - self.from) * progress
    }
}

impl Motion {
    /// Keep an interrupted fade's current opacity. Reduced motion reaches the target immediately.
    pub fn update(&mut self, shown: bool, now: Instant, reduced: bool) -> Option<Frame> {
        if reduced {
            self.shown = shown;
            self.step = None;
        } else if shown != self.shown {
            let from = self.step.map_or(f32::from(self.shown), |step| step.opacity(now));
            self.shown = shown;
            self.epoch += 1;
            self.step = Some(Frame {
                from,
                shown,
                at: now,
                epoch: self.epoch,
            });
        }
        if self
            .step
            .is_some_and(|step| now.saturating_duration_since(step.at) >= step.duration())
        {
            self.step = None;
        }
        self.step.or_else(|| {
            self.shown.then_some(Frame {
                from: 1.,
                shown: true,
                at: now - ENTER,
                epoch: self.epoch,
            })
        })
    }
}

pub fn render(seq: i64, actions: Div, count: usize, has_time: bool, frame: Option<Frame>) -> AnyElement {
    let Some(frame) = frame else {
        return div().into_any_element();
    };
    let width = 24. * count as f32 + 2. * count.saturating_sub(1) as f32;
    let gap = if has_time { 8. } else { 0. };
    let style = move |row: Stateful<Div>, opacity: f32| {
        // Layout snaps only at the fade boundaries. Animate opacity, as the design system requires.
        row.w(px(if opacity > 0. { width } else { 0. }))
            .ml(px(if opacity > 0. { gap } else { 0. }))
            .opacity(opacity)
            .when(opacity <= 0., |row| row.invisible())
    };
    let row = h_flex()
        .id(("message-actions", seq as u64))
        .h(px(24.))
        .flex_none()
        .overflow_hidden()
        .child(actions.w(px(width)).flex_none());
    if frame.at.elapsed() >= frame.duration() {
        return style(row, f32::from(frame.shown)).into_any_element();
    }
    row.with_animation(
        ("message-actions-fade", frame.epoch),
        Animation::new(frame.duration()),
        // Read elapsed time so unrelated transcript redraws cannot restart a fade.
        move |row, _| style(row, frame.opacity(Instant::now())),
    )
    .into_any_element()
}

/// How opaque a footer part is at `now`. With no frame the footer is hidden and settled.
fn opacity_at(frame: Option<Frame>, now: Instant) -> f32 {
    frame.map_or(0., |frame| frame.opacity(now))
}

/// A hover-only part of a message's footer (its time, the receipt's words, the model and cost line, a row of icons)
/// fades with the footer's `frame`, so every part arrives and leaves with the actions. Hidden, it keeps its place.
/// `name` tells the parts of one footer apart.
pub fn fade<E>(name: &'static str, part: E, frame: Option<Frame>) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    let style = |part: E, opacity: f32| part.opacity(opacity).when(opacity <= 0., |part| part.invisible());
    match frame {
        Some(frame) if frame.at.elapsed() < frame.duration() => part
            .with_animation((name, frame.epoch), Animation::new(frame.duration()), move |part, _| {
                style(part, frame.opacity(Instant::now()))
            })
            .into_any_element(),
        _ => style(part, opacity_at(frame, Instant::now())).into_any_element(),
    }
}

/// Whether a message takes Rewind and Edit (`edit-prompt.ts`'s `canEditMessage`): the person's own, still in the
/// conversation, in a session this build runs and has made. Whether each takes a click now is `action_now`.
pub fn can_act_on(runs_here: bool, linked: bool, rewound: bool, pending: bool) -> bool {
    runs_here && !linked && !rewound && !pending
}

/// An action beside a sent message's Copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageAction {
    Rewind,
    Edit,
}

/// Whether `action` takes a click now on a message that takes it (`can_act_on`), and its tooltip. Rewind waits for the
/// agent: while it runs, Rewind shows disabled with why. Edit does not wait: the editor opens, and its primary stops
/// the turn before it sends (Stop and send, `message_editor.rs`). A session's and a side chat's messages share it.
pub fn action_now(action: MessageAction, running: bool) -> (bool, &'static str) {
    match action {
        MessageAction::Rewind if running => (false, "Stop the agent before rewinding"),
        MessageAction::Rewind => (true, "Rewind to this message"),
        MessageAction::Edit => (true, "Edit this message"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn hidden_actions_release_space_after_the_exit() {
        let now = Instant::now();
        let mut motion = Motion::default();
        assert!(motion.update(false, now, false).is_none());
        assert_eq!(motion.update(true, now, false).unwrap().opacity(now), 0.);
        let visible = now + ENTER;
        assert_eq!(motion.update(true, visible, false).unwrap().opacity(visible), 1.);
        assert!(motion.update(false, visible, false).is_some());
        assert!(
            motion
                .update(false, visible + EXIT - Duration::from_millis(1), false)
                .is_some()
        );
        assert!(motion.update(false, visible + EXIT, false).is_none());
    }

    #[test]
    fn reversing_a_fade_preserves_opacity() {
        let now = Instant::now();
        let mut motion = Motion::default();
        let entering = motion.update(true, now, false).unwrap();
        let midway = now + ENTER / 2;
        let opacity = entering.opacity(midway);
        let exiting = motion.update(false, midway, false).unwrap();
        assert!((exiting.opacity(midway) - opacity).abs() < 0.001);
        let reenter = midway + EXIT / 2;
        assert!(
            (motion.update(true, reenter, false).unwrap().opacity(reenter) - exiting.opacity(reenter)).abs() < 0.001
        );
    }

    #[test]
    fn the_footer_fades_on_the_shared_motion_tokens() {
        let now = Instant::now();
        let mut motion = Motion::default();
        assert_eq!(opacity_at(motion.update(false, now, false), now), 0.);
        let entering = motion.update(true, now, false).unwrap();
        assert_eq!(entering.duration(), nexus_desktop_ui::motion::UI);
        let midway = now + nexus_desktop_ui::motion::UI / 2;
        let part = opacity_at(Some(entering), midway);
        assert!(part > 0. && part < 1.);
        let exiting = motion.update(false, now + nexus_desktop_ui::motion::UI, false).unwrap();
        assert_eq!(exiting.duration(), nexus_desktop_ui::motion::UI_EXIT);
        let gone = now + nexus_desktop_ui::motion::UI + nexus_desktop_ui::motion::UI_EXIT;
        assert_eq!(opacity_at(motion.update(false, gone, false), gone), 0.);
    }

    #[test]
    fn reduced_motion_cancels_a_fade_and_collapses_at_once() {
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.update(true, now, false);
        assert_eq!(motion.update(true, now, true).unwrap().opacity(now), 1.);
        assert!(motion.update(false, now, true).is_none());
    }

    #[test]
    fn only_your_own_live_messages_take_edit_and_rewind() {
        assert!(can_act_on(true, false, false, false));
        // Read-only (the Nexus app runs the session), a linked session's message, one rewound, a session not made yet.
        assert!(!can_act_on(false, false, false, false));
        assert!(!can_act_on(true, true, false, false));
        assert!(!can_act_on(true, false, true, false));
        assert!(!can_act_on(true, false, false, true));
    }

    #[test]
    fn edit_opens_while_the_agent_runs_but_rewind_waits() {
        assert_eq!(action_now(MessageAction::Edit, false), (true, "Edit this message"));
        // The editor's primary stops the turn first (Stop and send), so Edit takes a click while the agent runs.
        assert_eq!(action_now(MessageAction::Edit, true), (true, "Edit this message"));
        assert_eq!(
            action_now(MessageAction::Rewind, false),
            (true, "Rewind to this message")
        );
        assert_eq!(
            action_now(MessageAction::Rewind, true),
            (false, "Stop the agent before rewinding")
        );
    }
}
