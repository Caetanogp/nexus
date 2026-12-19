use serde_json::json;

use super::*;

#[test]
fn each_event_saves_the_kind_and_action_linear_sends_and_a_team_only_for_issues() {
    assert_eq!(
        filter(LinearEvent::IssueCreated, " team_1 "),
        json!({ "kind": "issue", "action": "create", "teamId": "team_1" })
    );
    assert_eq!(
        filter(LinearEvent::IssueChanged, "team_1"),
        json!({ "kind": "issue", "action": "update", "teamId": "team_1" })
    );
    assert_eq!(
        filter(LinearEvent::IssueCreated, ""),
        json!({ "kind": "issue", "action": "create" }),
        "every team"
    );
    assert_eq!(
        filter(LinearEvent::Comment, "team_1"),
        json!({ "kind": "comment", "action": "create" }),
        "a comment event carries no team"
    );
}

#[test]
fn a_saved_filter_reads_back_and_another_shape_does_not() {
    for event in LinearEvent::ALL {
        for team in ["", "team_1"] {
            let team = if event.has_team() { team } else { "" };
            assert_eq!(
                read(&filter(event, team)),
                Some(Watch {
                    event,
                    team: team.into()
                }),
                "{event:?} {team}"
            );
        }
    }
    for other in [
        json!({ "kind": "issue", "action": "remove" }),
        json!({ "kind": "project", "action": "create" }),
        json!({ "kind": "issue", "action": "create", "labelId": "l1" }),
        json!({ "kind": "comment", "action": "create", "teamId": "team_1" }),
        json!({ "kind": "issue" }),
    ] {
        assert_eq!(read(&other), None, "{other}");
    }
}

#[test]
fn a_row_names_the_team_by_name_when_known() {
    let teams = [LinearTeam {
        id: "team_1".into(),
        key: "ENG".into(),
        name: "Engineering".into(),
    }];
    assert_eq!(
        title(LinearEvent::IssueCreated, &team_label("team_1", &teams)),
        "A new issue in Engineering"
    );
    assert_eq!(
        title(LinearEvent::IssueChanged, &team_label("team_9", &teams)),
        "An issue changes in team_9"
    );
    assert_eq!(title(LinearEvent::IssueCreated, ""), "A new issue in any team");
    assert_eq!(title(LinearEvent::Comment, ""), "A Linear comment");
}
