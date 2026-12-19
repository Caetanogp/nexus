use nexus_client::agent_entries::Agent;
use nexus_client::agent_setup::SetupStep;

pub(super) fn detail(step: &SetupStep, agent: &str, browser_sign_in: bool) -> String {
    let detail = if browser_sign_in {
        "Sign in using your browser."
    } else if step.id == "plan_login" && step.done.is_none() && Agent::parse(agent) == Some(Agent::Opencode) {
        let command = Agent::Opencode.entry().sign_in.login_status;
        return format!("Run `{command}`. If it lists a sign-in, this step is done.");
    } else if step.done == Some(true) {
        "Done."
    } else if step.who == "admin" {
        "An owner or admin of your organization does this step."
    } else if step.done.is_none() {
        "Nexus cannot check this step, so it stays open here even after you do it."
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

    #[test]
    fn unchecked_claude_plan_login_keeps_the_browser_note() {
        assert_eq!(
            detail(&unchecked_plan_step(), "claude", true),
            "Sign in using your browser."
        );
    }

    #[test]
    fn unchecked_antigravity_plan_login_keeps_the_manual_note() {
        assert_eq!(
            detail(&unchecked_plan_step(), "antigravity", false),
            "Nexus cannot check this step, so it stays open here even after you do it."
        );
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
            "Run `opencode auth list`. If it lists a sign-in, this step is done."
        );
        step.id = "install";
        assert_eq!(
            detail(&step, "opencode", false),
            "Nexus cannot check this step, so it stays open here even after you do it."
        );
    }
}
