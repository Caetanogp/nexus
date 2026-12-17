use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::TestAppContext;
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use nexus_desktop_core::settings::{CloudClaudeAccount, MachineSetting, Settings};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::read_claude;
use serde_json::json;

use super::name;
use crate::cloud::CloudAccount;
use crate::workspace::Workspace;
use crate::workspace::machine_source::MachineSource;

fn saved() -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: true,
            hint: None,
            saved_at: None,
        },
        claude_accounts: vec![CloudClaudeAccount {
            id: "c_1".into(),
            label: "ana@personal.dev".into(),
            hint: String::new(),
            saved_at: 1,
            ..serde_json::from_value(json!({"id": "", "label": "", "hint": "", "savedAt": 0})).expect("an account")
        }],
        github: GithubAccount {
            connected: true,
            user: None,
            saved_at: None,
            via: None,
        },
    }
}

#[gpui_kit::test]
fn an_account_has_the_name_of_where_the_session_runs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let source = MachineSource::isolated();
        Workspace::with_machine_source(Arc::new(gateway), events, arrivals, false, source, window, cx)
    });
    workspace.update(cx, |workspace, _| {
        let mut settings = Settings::default();
        settings.machines.push(MachineSetting {
            id: "box".into(),
            name: "Cloud".into(),
            kind: "cloud".into(),
            ssh: String::new(),
            cloud: None,
        });
        workspace.machine_source.sync(&settings);
        let on = |id: &str, machine: Option<&str>| {
            let mut session = crate::workspace::session_keys::tests::session(id);
            session.agent = SessionAgent::Claude;
            session.machine = machine.map(String::from);
            session
        };
        workspace.code_list.archived = vec![on("here", None), on("cloud", Some("box")), on("server", Some("ssh-a"))];
        let email = json!({"account": {"email": "ana@acme.dev", "subscriptionType": "Claude Max"}});
        workspace
            .plan_probe
            .set_reading(Some(Ok(vec![read_claude(Some("a_1".into()), &email, None)])));
        workspace.cloud_ui.account = Some(Ok(saved()));

        assert_eq!(name(workspace, "here", Some("a_1")).as_deref(), Some("ana@acme.dev"));
        assert_eq!(
            name(workspace, "cloud", Some("c_1")).as_deref(),
            Some("ana@personal.dev")
        );
        // An account put there by another device, and a server's own sign-ins, have no name here.
        assert_eq!(name(workspace, "cloud", Some("c_9")), None);
        assert_eq!(name(workspace, "server", Some("a_1")), None);
    });
}
