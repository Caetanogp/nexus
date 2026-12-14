use super::*;

fn share(id: &str, audience: Value, role: &str, version: Option<u64>) -> Value {
    json!({"id": id, "status": "active", "audience": audience, "pageRole": role, "pageVersion": version,
        "viewerUrl": format!("/artifacts/{id}")})
}

fn ids(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

#[test]
fn reads_general_access_and_each_person_with_their_role() {
    let shares = [
        share("a", json!({"kind": "people", "people": ["bo@acme.com"]}), "edit", None),
        share("b", json!({"kind": "org"}), "view", Some(3)),
        share("c", json!({"kind": "teams", "teams": ["web", "core"]}), "view", Some(3)),
        share("d", json!({"kind": "public"}), "view", None),
    ];
    let access = Access::read(&shares);
    assert_eq!(
        access.general,
        Some((Audience::Org, Role::View)),
        "the newest of org and public"
    );
    assert_eq!(
        access.pin,
        Some(3),
        "the newest reader's share says the version; an editor's has none"
    );
    let members: Vec<_> = access
        .members
        .iter()
        .map(|member| (member.kind, member.id.as_str(), member.role))
        .collect();
    assert_eq!(
        members,
        [
            (Audience::People, "bo@acme.com", Role::Edit),
            (Audience::Teams, "web", Role::View),
            (Audience::Teams, "core", Role::View),
        ]
    );
}

#[test]
fn a_change_creates_what_is_new_and_revokes_what_it_replaces() {
    let shares = [
        share("org", json!({"kind": "org"}), "view", None),
        share(
            "ppl",
            json!({"kind": "people", "people": ["a@x.co", "b@x.co"]}),
            "view",
            None,
        ),
    ];
    let mut access = Access::read(&shares);
    access.set_member(Audience::People, "b@x.co", Some(Role::Edit));
    let (create, revoke) = plan(&shares, access.bodies(&Expiry::Never));
    assert_eq!(
        create,
        [
            json!({"audience": "people", "role": "view", "people": ["a@x.co"]}),
            json!({"audience": "people", "role": "edit", "people": ["b@x.co"]}),
        ]
    );
    assert_eq!(
        ids(&revoke),
        ["ppl"],
        "the organization's share holds and keeps its link"
    );

    // Nothing changed: nothing is sent.
    let (create, revoke) = plan(&shares, Access::read(&shares).bodies(&Expiry::Never));
    assert!(create.is_empty() && revoke.is_empty());

    // Only people with access, and no one: every share goes.
    let (create, revoke) = plan(&shares, Access::default().bodies(&Expiry::Never));
    assert!(create.is_empty());
    assert_eq!(ids(&revoke), ["org", "ppl"]);
}

#[test]
fn editing_people_keeps_an_existing_public_link_with_no_expiry() {
    let policy = json!({"artifacts.external.expiry": {"required": false, "maxDays": 30}});
    let shares = [share("public", json!({"kind": "public"}), "view", None)];
    let choices = public_expiry_choices(&policy, shares.first());
    let expiry = Expiry::selected(&choices[0].0, shares.first());
    let mut access = Access::read(&shares);
    access.set_member(Audience::People, "reader@example.org", Some(Role::View));
    let (create, revoke) = plan(&shares, access.bodies(&expiry));
    assert_eq!(
        create,
        [json!({"audience":"people", "role":"view", "people":["reader@example.org"]})]
    );
    assert!(revoke.is_empty());
    assert_eq!(public_expiry_choices(&policy, None)[0].0, "1d");

    let required = json!({"artifacts.external.expiry": {"required": true, "maxDays": 30}});
    assert_eq!(public_expiry_choices(&required, shares.first())[0].0, "1d");
    let mut dated = shares[0].clone();
    dated["expiresAt"] = json!("2027-01-01T00:00:00Z");
    let choices = public_expiry_choices(&policy, Some(&dated));
    assert_eq!(
        Expiry::selected(&choices[0].0, Some(&dated)),
        Expiry::At("2027-01-01T00:00:00Z".into())
    );
}

#[test]
fn readers_shares_carry_the_pin_and_a_public_link_its_expiry() {
    let access = Access {
        general: Some((Audience::Public, Role::View)),
        members: vec![Member {
            kind: Audience::Teams,
            id: "web".into(),
            role: Role::Edit,
        }],
        pin: Some(2),
    };
    assert_eq!(
        access.bodies(&Expiry::In("7d".into())),
        [
            json!({"audience": "public", "role": "view", "version": 2, "expiresIn": "7d"}),
            json!({"audience": "teams", "role": "edit", "teams": ["web"]}),
        ]
    );
    let kept = share("pub", json!({"kind": "public"}), "view", Some(2));
    let mut kept_at = kept.clone();
    kept_at["expiresAt"] = json!("2027-01-01T00:00:00Z");
    let at = Expiry::At("2027-01-01T00:00:00Z".into());
    let only_public = Access {
        members: Vec::new(),
        ..access
    };
    assert!(
        plan(&[kept_at.clone()], only_public.bodies(&at)).0.is_empty(),
        "the same expiry holds"
    );
    assert_eq!(
        plan(&[kept_at], only_public.bodies(&Expiry::In("1d".into()))).1,
        ["pub"],
        "a new expiry makes a new link"
    );
    assert_eq!(plan(&[kept], only_public.bodies(&at)).1, ["pub"]);
}

#[test]
fn roles_follow_the_audience_and_commenter_waits_for_its_flag() {
    let all = |kind| roles(kind).into_iter().map(Role::label).collect::<Vec<_>>();
    if COMMENTER {
        assert_eq!(all(Audience::Org), ["Viewer", "Commenter", "Editor"]);
        assert_eq!(added_role(), Role::Comment);
    } else {
        assert_eq!(all(Audience::Org), ["Viewer", "Editor"]);
        assert_eq!(all(Audience::External), ["Viewer"]);
        assert_eq!(added_role(), Role::View);
    }
    assert_eq!(all(Audience::Public), ["Viewer"], "a public link only views");
    assert!(
        !roles(Audience::External).contains(&Role::Edit),
        "people outside never edit"
    );
    assert_eq!(Role::from_key("comment"), Role::Comment);
    assert_eq!(Role::from_key(""), Role::View);
}

#[test]
fn copy_link_takes_general_access_else_the_newest_share() {
    let site = "https://nexus.example";
    let people = share("new", json!({"kind": "people", "people": ["a@x.co"]}), "view", None);
    let org = share("org", json!({"kind": "org"}), "view", None);
    assert_eq!(
        copy_link(&[people.clone(), org], site).as_deref(),
        Some("https://nexus.example/artifacts/org")
    );
    assert_eq!(
        copy_link(std::slice::from_ref(&people), site).as_deref(),
        Some("https://nexus.example/artifacts/new")
    );
    assert_eq!(copy_link(&[], site), None);
}

#[test]
fn the_foot_says_who_opens_the_link() {
    let mut access = Access::default();
    assert_eq!(who_opens(&access, "Acme"), "Only you can open it");
    access.set_member(Audience::People, "a@x.co", Some(Role::View));
    assert_eq!(who_opens(&access, "Acme"), "Only people with access can open this link");
    access.general = Some((Audience::Org, Role::View));
    assert_eq!(who_opens(&access, "Acme"), "Anyone at Acme can open this link");
    assert_eq!(general_label(Some(Audience::Public), "Acme"), "Anyone with the link");
    access.set_member(Audience::People, "a@x.co", None);
    assert!(access.members.is_empty());
}

#[test]
fn typed_names_find_members_teams_or_people_outside() {
    let people = [("ada@acme.com".to_string(), "Ada Lovelace".to_string())];
    let teams = [("web".to_string(), "Web".to_string())];
    let found = |typed| resolve(typed, &people, &teams);
    assert_eq!(found("ada lovelace"), Some((Audience::People, "ada@acme.com".into())));
    assert_eq!(found("ADA@acme.com"), Some((Audience::People, "ada@acme.com".into())));
    assert_eq!(found(" web "), Some((Audience::Teams, "web".into())));
    assert_eq!(
        found("Bo@Partner.com"),
        Some((Audience::External, "bo@partner.com".into()))
    );
    assert_eq!(found("nobody"), None);

    let mut access = Access::default();
    access.set_member(Audience::Teams, "web", Some(Role::View));
    let offered = suggestions("a", &people, &teams, &access, "me@acme.com");
    assert_eq!(
        offered,
        [(Audience::People, "ada@acme.com".to_string(), "Ada Lovelace".to_string())]
    );
    assert!(
        suggestions("ada", &people, &teams, &access, "ada@acme.com").is_empty(),
        "never you"
    );
    assert!(suggestions(" ", &people, &teams, &access, "me@acme.com").is_empty());
}

#[test]
fn the_source_saves_with_its_formats_extension() {
    assert_eq!(file_name("Q3 plan", source_extension(Some("md"))), "q3-plan.md");
    assert_eq!(file_name("Q3 plan", source_extension(Some("html"))), "q3-plan.html");
    assert_eq!(file_name("Q3 plan", "svg"), "q3-plan.svg");
    assert_eq!(file_name("", source_extension(None)), "nexus-chat.html");
}
