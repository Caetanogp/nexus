//! A Nexus sign-in that blocks an action: a setup line with Sign in, and the blocked action goes on by itself after
//! the sign-in. A Code session that could not start starts again;
//! the Assistant asks the message that was not sent again (`pages/agent/sign_in.rs` in the app). A prompt link opened while
//! signed out waits in `pending_links` and opens with the next account (`open_prompt_link`).
//!
//! The app's workspace (`workspace/nexus_sign_in.rs`) waits a failed start on [`START_KEY`] and calls
//! [`resume_after_sign_in`] once the new sign-in's account is read.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, Window};

use crate::{Fix, FixKey, SetupLine, SignIn};

/// The Code session start that waits for the sign-in.
pub const START_KEY: &str = "start:nexus-sign-in";
/// The Assistant's question that waits for the sign-in.
pub const ASSISTANT_KEY: &str = "assistant:nexus-sign-in";

/// What waits on a Nexus sign-in: each resumes once the account of the new sign-in is read.
const KEYS: [&str; 2] = [START_KEY, ASSISTANT_KEY];

/// The line's first words, and its second sentence.
pub const ENDED: &str = "Your Nexus sign-in ended.";
pub const WAITS: &str = "Your message waits here.";

/// A start refused because this app has no Nexus sign-in (`code_run.rs`, `nexus-remote`'s local host).
pub fn start_needs_sign_in(error: &str) -> bool {
    error.starts_with("Sign in to Nexus to start ") || error == "Sign in to Nexus to run Code sessions."
}

/// The setup line for a Nexus sign-in, with Sign in as the view's one white button.
pub fn line(key: &'static str, why: Option<&'static str>) -> SetupLine {
    let line = SetupLine::new(key, Lucide::LogIn, ENDED)
        .fix("Sign in", Fix::SignIn(SignIn::Nexus))
        .main();
    match why {
        Some(why) => line.why(why),
        None => line,
    }
}

/// Run what waits on a Nexus sign-in, once.
pub fn resume_after_sign_in(window: &mut Window, cx: &mut App) {
    for key in KEYS {
        crate::done(&FixKey::from(key), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn only_a_missing_nexus_sign_in_reads_as_one() {
        assert!(start_needs_sign_in("Sign in to Nexus to start Claude Code."));
        assert!(start_needs_sign_in("Sign in to Nexus to run Code sessions."));
        assert!(!start_needs_sign_in(
            "Start this local session while signed out of Nexus."
        ));
        assert!(!start_needs_sign_in("Sign in to Nexus to use your cloud machine."));
        assert!(!start_needs_sign_in("Claude Code is not installed."));
    }

    #[gpui_kit::test]
    fn a_sign_in_resumes_the_start_and_the_question_once(cx: &mut gpui_kit::TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;
        let window = cx.add_empty_window();
        let resumed = Rc::new(Cell::new(0));
        window.update(|_, cx| {
            for key in KEYS {
                let count = resumed.clone();
                crate::on_done(key, cx, move |_, _| count.set(count.get() + 1));
            }
        });
        window.update(resume_after_sign_in);
        assert_eq!(resumed.get(), 2);
        window.update(resume_after_sign_in);
        assert_eq!(resumed.get(), 2, "a later sign-in resumes nothing");
    }
}
