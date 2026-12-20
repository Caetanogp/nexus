use super::*;

fn project(id: &str, machine: Option<&str>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: None,
        pinned: false,
        remotes: Vec::new(),
        sessions: Vec::new(),
        machine: machine.map(str::to_string),
        added_at: 0,
        empty_workspace: false,
    }
}

#[test]
fn a_link_needs_gateway_mode_a_list_a_folder_here_and_a_listed_project() {
    let projects = [project("here", None), project("there", Some("server"))];
    let listed: &[&str] = &["prj_1", "prj_2"];
    let code = |gateway_mode: bool, listed: Option<&[&str]>, local: &str, gateway: Option<&str>| {
        refusal(
            gateway_mode,
            true,
            listed,
            &projects,
            local,
            gateway.map(|id| (id, false)),
        )
        .map(|error| error.code)
    };
    assert_eq!(code(true, Some(listed), "here", Some("prj_2")), None);
    assert_eq!(
        refusal(true, false, Some(listed), &projects, "here", Some(("prj_2", false))).map(|error| error.code),
        Some(OrchCode::Failed),
        "before the account read there is nowhere to save the pick"
    );
    // An undo puts back a pick whose project left the list, or before any list; still only for a folder here.
    let restore = |listed: Option<&[&str]>, local: &str| {
        refusal(true, true, listed, &projects, local, Some(("prj_9", true))).map(|error| error.code)
    };
    assert_eq!(restore(Some(listed), "here"), None);
    assert_eq!(restore(None, "here"), None);
    assert_eq!(restore(Some(listed), "there"), Some(OrchCode::BadInput));
    assert_eq!(
        code(true, Some(listed), "here", None),
        None,
        "an unlink names no project"
    );
    assert_eq!(
        code(false, Some(listed), "here", Some("prj_1")),
        Some(OrchCode::BadInput)
    );
    assert_eq!(
        code(true, None, "here", Some("prj_1")),
        Some(OrchCode::Failed),
        "not listed yet"
    );
    assert_eq!(
        code(true, Some(listed), "gone", Some("prj_1")),
        Some(OrchCode::BadInput)
    );
    assert_eq!(
        code(true, Some(listed), "there", None),
        Some(OrchCode::BadInput),
        "on a server"
    );
    assert_eq!(
        code(true, Some(listed), "here", Some("prj_9")),
        Some(OrchCode::BadInput)
    );
}
