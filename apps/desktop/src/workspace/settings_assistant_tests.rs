//! Settings › Assistant on the production Workspace: the row opens a page inside Settings, its rows and search hits
//! open the Assistant's views inside Settings, the pause works from the page, and without the Assistant the page says
//! why.
use super::super::navigation::test_backend::BackendProbe;
use super::super::settings_registry::{Dest, Visibility};
use super::super::settings_search::search;
use super::super::{SettingsSection, View, Workspace};
use super::views_tests::{answer, calls, fixture, privacy_body};
use crate::agent::Call;
use crate::pages::PageId;
use crate::pages::assistant_views::{ApprovalsPage, Asking, MemoryPage, OverviewPage, Part, PrivacyPage, VaultPage};
use gpui_kit::{AnyView, Entity, TestAppContext, VisualTestContext};
use nexus_desktop_core::agent_privacy::Request;
use serde_json::json;

/// The view Settings draws for `section`, once open.
fn shown(workspace: &Entity<Workspace>, section: SettingsSection, cx: &mut VisualTestContext) -> AnyView {
    workspace.update(cx, |workspace, _| {
        assert!(
            matches!(workspace.view, View::Settings(open) if open == section),
            "{section:?} is open in Settings"
        );
        workspace
            .settings
            .shell
            .views
            .iter()
            .find(|(each, _)| *each == section)
            .and_then(|(_, view)| view.clone())
            .expect("a view")
    })
}

fn open(workspace: &Entity<Workspace>, section: SettingsSection, cx: &mut VisualTestContext) -> AnyView {
    workspace.update_in(cx, |workspace, window, cx| workspace.open_settings(section, window, cx));
    cx.run_until_parked();
    shown(workspace, section, cx)
}

/// The Assistant row opens its own page inside Settings, not the Assistant's Memory view beside its chat. A row of it
/// opens its view inside Settings, and back returns to the page.
#[gpui_kit::test]
fn the_assistant_row_opens_its_page_and_views_inside_settings(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_dest(Dest::Assistant, window, cx)
    });
    cx.run_until_parked();
    let page = shown(&workspace, SettingsSection::Assistant, cx)
        .downcast::<OverviewPage>()
        .expect("the Assistant's page");
    assert_eq!(
        calls(&backend),
        [Call::Privacy(Request::Read)],
        "the page reads only the pause"
    );
    let read = Call::Privacy(Request::Read);
    answer(&backend, |call| *call == read, 200, privacy_body(false), cx);

    // Pause… asks first, with Privacy's own dialog, then pauses: the sidebar's row says Paused.
    let privacy = page.read_with(cx, |page, _| page.privacy());
    privacy.read_with(cx, |page, _| {
        assert!(page.read_pause(), "Pause… is ready");
        assert_eq!(page.paused_line(), None, "not paused yet");
    });
    privacy.update_in(cx, |page, window, cx| page.ask(Asking::Pause, window, cx));
    cx.run_until_parked();
    privacy.read_with(cx, |page, _| assert_eq!(page.asking(), Some(Asking::Pause)));
    privacy.update_in(cx, |page, window, cx| page.set_paused(true, window, cx));
    let pause = Call::Privacy(Request::set_pause(true).expect("a pause"));
    answer(
        &backend,
        |call| *call == pause,
        200,
        json!({ "paused": true, "pausedAt": "2026-11-17T14:02:00Z" }),
        cx,
    );
    privacy.read_with(cx, |page, _| assert!(page.paused_line().is_some(), "the paused bar"));
    workspace.update(cx, |workspace, _| assert!(workspace.assistant.paused));

    // Each row opens its view in Settings.
    let expect = |part: Part, view: &AnyView| match part {
        Part::Memory => assert!(view.clone().downcast::<MemoryPage>().is_ok()),
        Part::Approvals => assert!(view.clone().downcast::<ApprovalsPage>().is_ok()),
        Part::Vault => assert!(view.clone().downcast::<VaultPage>().is_ok()),
        Part::Privacy => assert!(view.clone().downcast::<PrivacyPage>().is_ok()),
        Part::Watches => {}
    };
    for part in Part::ALL {
        let view = open(&workspace, SettingsSection::AssistantView(part), cx);
        expect(part, &view);
    }
    assert!(calls(&backend).contains(&Call::Memory));

    // Back goes to the page before, in Settings.
    workspace.update_in(cx, |workspace, window, cx| workspace.go(-1, window, cx));
    cx.run_until_parked();
    let _vault = shown(&workspace, SettingsSection::AssistantView(Part::Vault), cx);

    // A link from a view to another view Settings lists stays in Settings; Discover opens beside the Assistant.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_assistant_from_settings(PageId::AgentApprovals, window, cx)
    });
    cx.run_until_parked();
    let _approvals = shown(&workspace, SettingsSection::AssistantView(Part::Approvals), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_assistant_from_settings(PageId::AgentDiscover, window, cx)
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        assert!(matches!(workspace.view, View::Page(PageId::AgentDiscover)))
    });
}

/// A Settings search hit for one of the Assistant's views opens it inside Settings.
#[gpui_kit::test]
fn an_assistant_search_hit_opens_its_view_inside_settings(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let visibility = Visibility::all().with_assistant(true);
    for (query, part) in [
        ("passwords", Part::Vault),
        ("revoke all", Part::Privacy),
        ("memory", Part::Memory),
    ] {
        let hit = search(query, &visibility)
            .into_iter()
            .find(|hit| hit.dest == Dest::Assistant && hit.anchor == Some(part.anchor()))
            .unwrap_or_else(|| panic!("{query}"));
        assert_eq!(hit.section, Some(SettingsSection::AssistantView(part)), "{query}");
        workspace.update_in(cx, |workspace, window, cx| workspace.open_hit(&hit, window, cx));
        cx.run_until_parked();
        let _view = shown(&workspace, SettingsSection::AssistantView(part), cx);
    }
}

/// Without the Assistant here, the page stays in Settings and says why; a view's address opens the page.
#[gpui_kit::test]
fn without_the_assistant_the_page_says_why(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.agent = false;
        assert_eq!(
            workspace.assistant_away(),
            Some(super::super::settings_assistant::Away::NoAgent)
        );
        workspace.open_settings(SettingsSection::AssistantView(Part::Memory), window, cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        assert!(matches!(workspace.view, View::Settings(SettingsSection::Assistant)));
        assert!(
            workspace.settings.shell.views.iter().all(|(_, view)| view.is_none()),
            "nothing of the Assistant is built"
        );
    });
    assert!(calls(&backend).is_empty(), "no call to an agent API that is not here");
}
