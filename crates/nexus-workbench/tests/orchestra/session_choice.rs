use super::*;
use nexus_workbench::event::Project;
use nexus_workbench::linked::Subsessions;
use nexus_workbench::session_choice::Preference;

fn project(s: &Setup, name: &str) -> Project {
    let repo = s.root.join(name);
    std::fs::create_dir_all(&repo).expect("project folder");
    git(&repo, &["init", "--quiet", "--initial-branch", "main"]);
    git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "one"]);
    let project = s.workbench.add_project(&repo).expect("project");
    s.workbench
        .set_claude_trust(&project.id, true)
        .expect("trusted project");
    project
}

fn cross_start(key: &str, project: &str) -> Value {
    let mut call = start_call(key);
    call["params"]["arguments"]["project"] = json!(project);
    call
}

#[tokio::test]
async fn a_signed_out_cross_project_start_asks_and_cannot_remember() {
    let s = setup_timed("choice-cross-signed-out", timing());
    let target = project(&s, "target");
    s.workbench
        .set_session_start_preference(&target.id, Preference::New)
        .expect("saved choice from the previous sign-in");
    s.workbench.set_subsessions(Subsessions {
        first_start: Preference::New,
        ..Default::default()
    });
    *s.host.choice_identity.lock().expect("identity") = None;
    let lead = lead_from(s, "Plan the release").await;
    let mut stream = open_call(&lead.at, &cross_start("signed-out", &target.id)).await;
    let card = pending_choice(&lead).await;
    assert!(card.cross_project);
    assert!(!card.can_remember);
    let wb = &lead.s.workbench;
    assert_eq!(
        wb.answer_session_start(&lead.id, &card.id, Preference::New, true),
        Err("Sign in before saving a session preference.".into())
    );
    wb.answer_session_start(&lead.id, &card.id, Preference::Here, false)
        .expect("continue here once");
    assert_eq!(result_data(&read_answer(&mut stream).await)["choice"], "here");
    done(lead).await;
}

#[tokio::test]
async fn a_second_cross_project_hop_uses_the_final_projects_choice() {
    let lead = lead("choice-cross-second-hop").await;
    let middle = project(&lead.s, "middle");
    let target = project(&lead.s, "target");
    let wb = &lead.s.workbench;
    wb.set_orchestration_limits(bounded());
    wb.set_session_start_preference(&middle.id, Preference::New)
        .expect("saved choice for the middle project");
    let first = result_data(&post(&lead.at, &cross_start("middle", &middle.id)).await);
    let id = first["session_id"].as_str().expect("middle session id").to_string();
    assert_eq!(thread(wb, &id).project_id, middle.id);
    let launch = launched(&lead.s, |l| endpoint(l).is_some_and(|at| at.token != lead.at.token)).await;
    let middle_lead = Lead {
        s: lead.s,
        id,
        at: endpoint(&launch).expect("middle session endpoint"),
    };
    let wb = &middle_lead.s.workbench;
    let mut stream = open_call(&middle_lead.at, &cross_start("target-first", &target.id)).await;
    let card = pending_choice(&middle_lead).await;
    assert_eq!(card.workspace, target.path);
    wb.answer_session_start(&middle_lead.id, &card.id, Preference::New, true)
        .expect("remember New for the final project");
    assert_eq!(result_data(&read_answer(&mut stream).await)["choice"], "new");

    wb.set_session_start_preference(&middle.id, Preference::Ask)
        .expect("change the middle project's choice");
    let next = result_data(&post(&middle_lead.at, &cross_start("target-next", &target.id)).await);
    let id = next["session_id"].as_str().expect("final session id");
    assert_eq!(thread(wb, id).project_id, target.id);
    done(middle_lead).await;
}

#[tokio::test]
async fn a_saved_new_cannot_override_cross_project_admission() {
    let lead = lead("choice-cross-admission").await;
    let target = project(&lead.s, "target");
    let wb = &lead.s.workbench;
    wb.set_session_start_preference(&target.id, Preference::New)
        .expect("save New for the target project");

    for (enabled, trusted, code) in [(false, true, "cross_project_off"), (true, false, "project_untrusted")] {
        wb.set_subsessions(Subsessions {
            cross_project_on: enabled,
            ..Default::default()
        });
        wb.set_claude_trust(&target.id, trusted).expect("set target trust");
        let answer = stream_result(&post(&lead.at, &cross_start(code, &target.id)).await);
        assert_eq!(answer["result"]["isError"], true);
        let data: Value = serde_json::from_str(answer["result"]["content"][0]["text"].as_str().expect("tool reply"))
            .expect("refusal data");
        assert_eq!(data["code"], code);
        assert!(thread(wb, &lead.id).start_choices.is_empty());
        assert!(wb.list_children(&lead.id).expect("children").sessions.is_empty());
    }
    done(lead).await;
}

#[tokio::test]
async fn a_cross_project_card_keeps_its_target_when_the_selector_changes() {
    let lead = lead("choice-cross-renamed").await;
    let target = project(&lead.s, "target");
    let replacement = project(&lead.s, "replacement");
    let wb = &lead.s.workbench;
    let mut stream = open_call(&lead.at, &cross_start("renamed", &target.name)).await;
    let card = pending_choice(&lead).await;
    assert_eq!(card.workspace, target.path);
    wb.rename_project(&target.id, "renamed").expect("rename the target");
    wb.rename_project(&replacement.id, &target.name)
        .expect("reuse the former name");
    wb.answer_session_start(&lead.id, &card.id, Preference::New, false)
        .expect("approve the project shown on the card");
    let answer = result_data(&read_answer(&mut stream).await);
    let id = answer["session_id"].as_str().expect("child id");
    assert_eq!(thread(wb, id).project_id, target.id);
    done(lead).await;
}

#[tokio::test]
async fn a_saved_ask_on_the_target_beats_a_global_new_default() {
    let s = setup_timed("choice-cross-ask-over-default", timing());
    let target = project(&s, "target");
    s.workbench
        .set_session_start_preference(&target.id, Preference::Ask)
        .expect("save Ask for the target project");
    s.workbench.set_subsessions(Subsessions {
        first_start: Preference::New,
        ..Default::default()
    });
    let lead = lead_from(s, "Plan the release").await;
    let wb = &lead.s.workbench;
    let mut stream = open_call(&lead.at, &cross_start("ask-over-default", &target.id)).await;
    let card = pending_choice(&lead).await;
    assert!(card.cross_project);
    assert_eq!(card.workspace, target.path);
    wb.answer_session_start(&lead.id, &card.id, Preference::Here, false)
        .expect("continue here once");
    assert_eq!(result_data(&read_answer(&mut stream).await)["choice"], "here");
    done(lead).await;
}
