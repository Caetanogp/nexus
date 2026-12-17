//! Settings' subsession settings on a server or a cloud machine (`host_subsessions`): the app hands them when it
//! connects and after each save. The host takes the app's switches and watch-notice cap. The limits stay the host's
//! own, [`crate::SERVER_LIMITS`]: the loop guard only (#1516). An app that still hands saved depth, children, starts,
//! automatic-turn or spend limits turns none of them on. Until the app hands them, and after a restart, the host runs
//! with its own settings.

use nexus_workbench::Subsessions;
use nexus_workbench::orchestra::handed_subsessions::HandedSubsessions;
use serde_json::Value;

/// Applies the app's settings in `args`. The app's own background service reads Settings itself, so it refuses them.
pub(crate) fn take(workbench: &nexus_workbench::Workbench, on_service: bool, args: Value) -> Result<(), String> {
    if on_service {
        return Err("The background service reads the app's Settings itself.".into());
    }
    let handed: HandedSubsessions =
        serde_json::from_value(args).map_err(|error| format!("Not subsession settings: {error}."))?;
    workbench.set_subsessions(settings(&handed)?);
    Ok(())
}

/// The settings the host runs with: the app's, with the host's own limits.
fn settings(handed: &HandedSubsessions) -> Result<Subsessions, String> {
    Ok(Subsessions {
        limits: crate::SERVER_LIMITS,
        ..handed.settings()?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_workbench::Limits;
    use serde_json::json;

    /// An older app hands the limits the person saved before #1516: the host applies none of them, and keeps the
    /// loop guard at its own count.
    #[test]
    fn saved_limits_from_an_older_app_turn_nothing_on() {
        let handed: HandedSubsessions = serde_json::from_value(json!({
            "on": true,
            "watchNoticeLimit": 27,
            "crossAgentOff": true,
            "limits": {
                "maxDepth": 1, "maxLiveChildren": 1, "maxLiveLinked": 1, "maxChildWorktrees": 1,
                "maxStarts": 1, "maxAutoTurns": 1, "maxIdleWaits": 2, "crewSpendUsd": 0.5
            }
        }))
        .expect("decodes");
        let run = settings(&handed).expect("settings");
        assert_eq!(run.limits, Limits::loop_guard());
        assert_eq!(run.watch_notice_limit.cap(), Some(27), "the app's other settings apply");
        assert!(run.cross_agent_off);
    }

    /// An app that hands no limits at all runs with the loop guard too.
    #[test]
    fn no_limits_from_the_app_keep_the_loop_guard() {
        let handed: HandedSubsessions = serde_json::from_value(json!({"on": true})).expect("decodes");
        assert_eq!(settings(&handed).expect("settings").limits, crate::SERVER_LIMITS);
    }
}
