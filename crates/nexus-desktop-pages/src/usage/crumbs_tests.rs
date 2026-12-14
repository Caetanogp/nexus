//! A deep team path wraps inside the page instead of running past its edge.

#[path = "../budgets_test_support.rs"]
#[allow(dead_code)] // The shared fixture has fields this page does not read.
mod support;

use super::{By, Load, Report, Tab, UsagePage};
use gpui_kit::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div, px,
};
use serde_json::json;

struct Narrow(Entity<UsagePage>);
impl Render for Narrow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(640.)).h(px(800.)).child(self.0.clone())
    }
}

#[gpui_kit::test]
fn a_deep_team_path_stays_inside_the_page(cx: &mut TestAppContext) {
    support::init(cx);
    let gateway = support::backend::BackendFixture::new();
    let report = Report::parse(&json!({
        "from": "2026-12-01", "to": "2026-12-03", "groupBy": "team", "scope": "org",
        "under": { "name": "Factory Services Frontend Interfaces", "slug": "fsfi", "path": [
            { "name": "Factory", "slug": "factory" },
            { "name": "Factory Services", "slug": "fs" },
            { "name": "Factory Services Frontend", "slug": "fsf" }
        ] },
        "totals": { "spentUsd": 0.28, "calls": 21, "inputTokens": 7100, "outputTokens": 884,
            "callsByStatus": { "settled": 21, "failed": 0, "refused": 0, "released": 0 }, "errorRate": 0 },
        "groups": [], "series": []
    }))
    .unwrap();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let page = cx.new(|cx| {
            let mut page = UsagePage::new(support::ctx(window, gateway), window, cx);
            page.tab = Tab::Breakdown;
            page.by = By::Team;
            page.under = Some("fsfi".into());
            page.whole = Some(Load::Ready(report.clone()));
            page.breakdown = Load::Ready(report);
            page
        });
        Narrow(page)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let crumbs = cx.debug_bounds("usage-crumbs").expect("the breadcrumb draws");
    assert!(crumbs.right() <= px(640.), "the breadcrumb runs past the 640 px page");
    assert!(crumbs.size.height > px(24.), "a deep path wraps onto a second line");
}
