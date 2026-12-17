//! Presentation rules shared by the channel list, threads and search.
use super::*;
use chrono::{DateTime, Local, NaiveDate};

/// Allow room for the conversation at the current UI scale. Below that width, a thread
/// takes the place of its channel and the arrow in the header returns to the parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub pane: f32,
    pub thread: f32,
    pub compact: bool,
}

impl Layout {
    /// Width is already net of the native Nexus sidebar. Board never resizes that sidebar.
    pub fn at(width: f32, height: f32, secondary: bool) -> Self {
        let thread = if secondary && width >= 810. {
            (width * 0.4).clamp(364., 440.)
        } else {
            0.
        };
        Self {
            pane: (width - thread).max(0.),
            thread,
            compact: height < 540.,
        }
    }

    /// With the sidebar hidden, the six native navigation buttons precede the
    /// conversation heading. Keep the split boundary aligned with the body.
    pub fn with_title_controls(mut self, visible: bool) -> Self {
        if visible {
            let controls = 10. + 6. * 28. + 6. * 2. + 4. + 8.;
            let traffic = if cfg!(target_os = "macos") {
                tokens::TRAFFIC_LIGHTS + 2.
            } else {
                0.
            };
            self.pane = (self.pane - controls - traffic).max(0.);
        }
        self
    }
}

pub(super) fn initials(name: &str) -> String {
    let letters: String = name
        .trim_start_matches('@')
        .split('@')
        .next()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .take(2)
        .collect();
    if letters.is_empty() { "?".into() } else { letters }
}

pub(super) fn date_time(value: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|at| at.with_timezone(&Local))
}

pub(super) fn clock(value: &str) -> String {
    date_time(value)
        .map(|at| at.format("%-H:%M").to_string())
        .unwrap_or_default()
}

pub(super) fn day(date: NaiveDate, today: NaiveDate) -> String {
    if date == today {
        "Today".into()
    } else if Some(date) == today.pred_opt() {
        "Yesterday".into()
    } else {
        date.format("%B %-d, %Y").to_string()
    }
}

pub(super) fn preview(m: &Message) -> String {
    if m.deleted {
        "Message deleted".to_owned()
    } else {
        m.text
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .or_else(|| m.attachments.first().map(|a| a.name.as_str()))
            .unwrap_or("Attachment")
            .chars()
            .take(140)
            .collect()
    }
}

pub(super) fn is_bot(m: &Message) -> bool {
    m.by.profile.is_some()
        || m.author
            .as_ref()
            .is_some_and(|a| matches!(a.kind.as_str(), "agent" | "deployment" | "workflow" | "bot"))
}

pub(super) fn emoji_mark(name: &str) -> &str {
    match name.trim_matches(':') {
        "thumbs_up" | "+1" | "thumbsup" => "👍",
        "thumbs_down" | "-1" | "thumbsdown" => "👎",
        "eyes" => "👀",
        "red_heart" | "heart" => "❤️",
        "party" | "party_popper" | "tada" => "🎉",
        "check" | "check_mark_button" | "white_check_mark" | "heavy_check_mark" => "✅",
        "fire" => "🔥",
        "rocket" => "🚀",
        "clap" | "clapping_hands" => "👏",
        "laugh" | "joy" | "face_with_tears_of_joy" => "😂",
        "smile" | "slightly_smiling_face" => "😊",
        "wave" => "👋",
        "thinking" | "thinking_face" => "🤔",
        "pray" => "🙏",
        "100" => "💯",
        "star" => "⭐",
        "sparkles" => "✨",
        "raised_hands" => "🙌",
        "x" => "❌",
        _ => name,
    }
}

/// The service may canonicalize the emoji on write. A second click must use
/// the key that owns the existing count, including when invoked from the picker.
pub(in crate::workspace::channels) fn reaction_key<'a>(message: &'a Message, name: &'a str) -> &'a str {
    message
        .reactions
        .keys()
        .find(|k| emoji_mark(k) == emoji_mark(name))
        .map_or(name, String::as_str)
}

impl Channels {
    pub(in crate::workspace::channels) fn author_name<'m>(&'m self, m: &'m Message) -> &'m str {
        if let Some(profile) = m.by.profile.as_deref().filter(|name| !name.is_empty()) {
            return if profile == "nexus" { "Nexus" } else { profile };
        }
        let known = self.session.as_ref().and_then(|s| {
            if m.by.actor == s.actor {
                Some(s.own_name.as_str())
            } else {
                m.by.actor
                    .strip_prefix("nexus:user:")
                    .and_then(|id| s.people.get(id))
                    .map(String::as_str)
            }
        });
        known
            .filter(|s| !s.is_empty())
            .or_else(|| {
                m.author
                    .as_ref()
                    .map(|a| {
                        if a.name.is_empty() {
                            a.handle.as_str()
                        } else {
                            a.name.as_str()
                        }
                    })
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("Unknown member")
    }

    pub(in crate::workspace::channels) fn channel_title(&self) -> String {
        let Some(path) = self.destination.path.as_deref() else {
            return "Board".into();
        };
        if self.directory.room(path).is_some() {
            self.path_label(path).trim_start_matches("@ ").to_string()
        } else {
            self.directory.name(path).to_string()
        }
    }

    pub(in crate::workspace::channels) fn placeholder(&self, pane: Pane) -> String {
        if pane == Pane::Thread {
            "Reply in thread".into()
        } else if let Some(path) = self.destination.path.as_deref() {
            let prefix = if self.directory.room(path).is_some() { "" } else { "#" };
            format!("Message {prefix}{}", self.channel_title())
        } else {
            "Write a message".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, clock, day, emoji_mark, initials};
    use chrono::NaiveDate;

    #[test]
    fn a_thread_never_squeezes_the_composer_into_a_third_column() {
        for width in 240..=2400 {
            let width = width as f32;
            let regular = Layout::at(width, 900., false);
            let split = Layout::at(width, 480., true);
            assert_eq!(regular.pane, width);
            assert_eq!(regular.thread, 0.);
            assert!(split.compact);
            assert!((split.pane + split.thread - width).abs() < 0.001);
            if width < 810. {
                assert_eq!(split.thread, 0.);
            } else {
                assert!(split.pane >= 445.);
                assert!((364. ..=440.).contains(&split.thread));
            }
        }
    }

    #[test]
    fn the_collapsed_sidebar_leaves_room_for_the_channel_name_at_high_zoom() {
        let panel = Layout::at(720. / 1.2, 480. / 1.2, false);
        assert_eq!(panel.with_title_controls(false), panel);
        let header = panel.with_title_controls(true);
        assert!((280. ..=400.).contains(&header.pane));
        let split = Layout::at(810., 600., true);
        assert_eq!(split.with_title_controls(true).thread, split.thread);
        assert!(split.with_title_controls(true).pane >= 150.);
    }

    #[test]
    fn use_local_calendar_days_and_never_leak_a_wire_timestamp() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).expect("date");
        assert_eq!(day(today, today), "Today");
        assert_eq!(day(today.pred_opt().expect("previous day"), today), "Yesterday");
        let time = clock("2026-01-01T12:34:56.789Z");
        assert!(time.contains(':') && time.len() <= 5);
        assert_eq!(clock("invalid"), "");
    }

    #[test]
    fn human_labels_work_with_unicode_and_reaction_aliases() {
        assert_eq!(initials("João Diniz"), "JD");
        assert_eq!(initials("李·文 赵"), "李赵");
        assert_eq!(initials("alex.kim@example.test"), "AK");
        assert_eq!(emoji_mark("thumbs_up"), emoji_mark("+1"));
        assert_eq!(emoji_mark("party_popper"), "🎉");
        assert_eq!(emoji_mark("party"), emoji_mark("tada"));
        assert_eq!(emoji_mark("check"), emoji_mark("white_check_mark"));
        assert_eq!(emoji_mark("custom"), "custom");
    }
}
