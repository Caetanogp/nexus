use nexus_client::agent_entries::Agent;
use nexus_client::agent_setup::SetupStep;

/// What a step Nexus cannot check says: it stays open, and the count above leaves it out.
const UNCHECKED: &str = "Nexus cannot check this step, so it is not counted above and stays open even after you do it.";

/// "1 of 2 done": the steps Nexus can check. A step it cannot check never turns done, so it is not in the count.
pub(super) fn progress(steps: &[SetupStep]) -> String {
    let checked = steps.iter().filter(|step| step.done.is_some());
    let (done, total) = checked.fold((0, 0), |(done, total), step| {
        (done + (step.done == Some(true)) as usize, total + 1)
    });
    if total == 0 {
        "Nexus cannot check these".into()
    } else {
        format!("{done} of {total} done")
    }
}

pub(super) fn detail(step: &SetupStep, agent: &str, browser_sign_in: bool) -> String {
    let detail = if browser_sign_in {
        "Sign in using your browser."
    } else if step.id == "plan_login" && step.done.is_none() && Agent::parse(agent) == Some(Agent::Opencode) {
        let command = Agent::Opencode.entry().sign_in.login_status;
        return format!("Run `{command}`. If it lists a sign-in, this step is done. It is not counted above.");
    } else if step.done == Some(true) {
        "Done."
    } else if step.who == "admin" {
        "An owner or admin of your organization does this step."
    } else if step.done.is_none() {
        UNCHECKED
    } else {
        "You do this step on this computer."
    };
    detail.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unchecked_plan_step() -> SetupStep {
        SetupStep {
            id: "plan_login",
            who: "you",
            text: String::new(),
            command: None,
            done: None,
        }
    }

    fn step(done: Option<bool>) -> SetupStep {
        SetupStep {
            done,
            ..unchecked_plan_step()
        }
    }

    #[test]
    fn a_step_nexus_cannot_check_is_left_out_of_the_count() {
        // Installed, and the sign-in cannot be checked: setup is done as far as Nexus can tell.
        assert_eq!(progress(&[step(Some(true)), step(None)]), "1 of 1 done");
        assert_eq!(
            progress(&[step(Some(false)), step(Some(true)), step(None)]),
            "1 of 2 done"
        );
        assert_eq!(progress(&[step(None), step(None)]), "Nexus cannot check these");
    }

    #[test]
    fn unchecked_claude_plan_login_keeps_the_browser_note() {
        assert_eq!(
            detail(&unchecked_plan_step(), "claude", true),
            "Sign in using your browser."
        );
    }

    #[test]
    fn unchecked_antigravity_plan_login_keeps_the_manual_note() {
        assert_eq!(detail(&unchecked_plan_step(), "antigravity", false), UNCHECKED);
    }

    #[test]
    fn an_unchecked_step_offers_no_skip_because_the_page_has_none() {
        let text = detail(&unchecked_plan_step(), "antigravity", false);
        assert!(!text.contains("Skip"), "{text}");
    }

    #[test]
    fn unchecked_opencode_plan_login_names_its_check_command() {
        let mut step = unchecked_plan_step();
        assert_eq!(
            detail(&step, "opencode", false),
            "Run `opencode auth list`. If it lists a sign-in, this step is done. It is not counted above."
        );
        step.id = "install";
        assert_eq!(detail(&step, "opencode", false), UNCHECKED);
    }
}
