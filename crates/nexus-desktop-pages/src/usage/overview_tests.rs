//! Overview's budget panel and the page's head keep their text apart at any width: side by side when wide, stacked
//! when narrow.

#[path = "../budgets_test_support.rs"]
#[allow(dead_code)] // The shared fixture has fields this page does not read.
mod support;

use super::{Budgets, Load, Report, Spend, Tab, UsagePage};
use gpui_kit::{
    AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px,
};
use serde_json::json;

struct Sized(Entity<UsagePage>, f32);
impl Render for Sized {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(self.1)).h(px(1200.)).child(self.0.clone())
    }
}

/// The Overview of an organization with a $10 budget, drawn `width` px wide.
fn overview(width: f32, cx: &mut TestAppContext) -> &mut VisualTestContext {
    support::init(cx);
    let gateway = support::backend::BackendFixture::new();
    let report = Report::parse(&json!({
        "from": "2026-12-01", "to": "2026-12-09", "groupBy": "team", "scope": "org",
        "totals": { "spentUsd": 2.08, "calls": 218, "inputTokens": 0, "outputTokens": 0,
            "callsByStatus": { "settled": 214, "failed": 0, "refused": 4, "released": 0 }, "errorRate": 0,
            "overspendPrevented": { "calls": 4, "amountUsd": 6.17 } },
        "groups": [], "series": []
    }))
    .unwrap();
    let budgets = Budgets::parse(&json!({
        "period": "2026-12", "periodStart": "2026-12-01T00:00:00Z", "resetsAt": "2027-01-01T00:00:00Z",
        "scope": "org", "canManage": true, "canGrant": true,
        "people": [
            { "userId": "u1", "role": "owner", "limitUsd": 5, "source": "default", "spentUsd": 1,
              "reservedUsd": 0, "remainingUsd": 4, "atLimit": false, "overspendsPrevented": 0 },
            { "userId": "u2", "role": "member", "limitUsd": 5, "source": "default", "spentUsd": 0,
              "reservedUsd": 0, "remainingUsd": 5, "atLimit": false, "overspendsPrevented": 0 }
        ]
    }))
    .unwrap();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let page = cx.new(|cx| {
            let mut ctx = support::ctx(window, gateway);
            ctx.org_name = "Nexus Labs".into();
            let mut page = UsagePage::new(ctx, window, cx);
            page.tab = Tab::Overview;
            // No reset date: the pace runs over the current month, so its line always draws.
            page.spend = Load::Ready(Spend {
                budget: Some(10.),
                spent: 2.08,
                reserved: 0.,
                remaining: 7.92,
                period: Some("month".into()),
                resets_at: None,
            });
            page.budgets = Load::Ready(budgets);
            page.now = Load::Ready(report.clone());
            page.before = Load::Ready(report);
            page
        });
        Sized(page, width)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} draws"))
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(0.5) && inner.right() <= outer.right() + px(0.5)
}

/// The budget column's text stays inside it and apart, and the three captions keep a gap between them.
fn assert_budget_text_apart(cx: &mut VisualTestContext) {
    let budget = bounds(cx, "usage-budget");
    let figures = bounds(cx, "usage-figures");
    assert!(!budget.intersects(&figures), "the budget and the figures overlap");
    for selector in ["usage-budget-amount", "usage-budget-of", "usage-budget-pace"] {
        assert!(
            inside(bounds(cx, selector), budget),
            "{selector} runs out of the budget column"
        );
    }
    assert!(
        !bounds(cx, "usage-budget-amount").intersects(&bounds(cx, "usage-budget-of")),
        "the amount and \"of $10 budget\" overlap"
    );
    let captions = ["usage-budget-start", "usage-budget-left", "usage-budget-resets"].map(|s| bounds(cx, s));
    for pair in captions.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(
            inside(a, budget) && inside(b, budget),
            "a caption runs out of the budget column"
        );
        let same_line = a.top() == b.top();
        assert!(
            if same_line {
                b.left() - a.right() >= px(12.)
            } else {
                b.top() >= a.bottom()
            },
            "two captions touch: {a:?} {b:?}"
        );
    }
}

/// The head keeps "Nexus Labs · Dec 1 – Dec 9, UTC" on one line, beside the range or above it.
fn assert_head_apart(cx: &mut VisualTestContext) {
    let subtitle = bounds(cx, "usage-subtitle");
    let range = bounds(cx, "usage-range");
    assert!(subtitle.size.height < px(24.), "the subtitle wraps: {subtitle:?}");
    assert!(
        !bounds(cx, "usage-title").intersects(&range),
        "the title and the range overlap"
    );
}

#[gpui_kit::test]
fn a_wide_budget_panel_sits_beside_its_figures(cx: &mut TestAppContext) {
    let cx = overview(950., cx);
    let budget = bounds(cx, "usage-budget");
    let figures = bounds(cx, "usage-figures");
    assert!(
        figures.left() >= budget.right() - px(1.),
        "the figures sit right of the budget"
    );
    assert_eq!(figures.top(), budget.top(), "the two columns share the row");
    assert!(budget.size.width > px(500.), "the budget takes the spare width");
    assert_budget_text_apart(cx);
    // At this width everything fits on one line.
    let captions = ["usage-budget-start", "usage-budget-left", "usage-budget-resets"].map(|s| bounds(cx, s));
    assert!(
        captions.iter().all(|c| c.top() == captions[0].top()),
        "the captions share one line"
    );
    let (amount, of) = (bounds(cx, "usage-budget-amount"), bounds(cx, "usage-budget-of"));
    assert!(
        of.left() >= amount.right() && of.top() < amount.bottom(),
        "\"of $10 budget\" sits beside the amount"
    );
    assert_head_apart(cx);
    assert!(
        bounds(cx, "usage-range").top() < bounds(cx, "usage-subtitle").bottom(),
        "the range sits beside the title"
    );
}

#[gpui_kit::test]
fn a_narrow_budget_panel_stacks_its_figures_under_it(cx: &mut TestAppContext) {
    let cx = overview(600., cx);
    let budget = bounds(cx, "usage-budget");
    let figures = bounds(cx, "usage-figures");
    assert!(
        figures.top() >= budget.bottom() - px(1.),
        "the figures sit under the budget"
    );
    assert_eq!(
        figures.size.width, budget.size.width,
        "the stacked figures fill the card"
    );
    assert_budget_text_apart(cx);
    assert_head_apart(cx);
}

#[gpui_kit::test]
fn a_very_narrow_page_wraps_the_budget_text(cx: &mut TestAppContext) {
    // About the width of the settings content beside an open sidebar on a laptop.
    let cx = overview(400., cx);
    assert_budget_text_apart(cx);
    assert_head_apart(cx);
    let subtitle = bounds(cx, "usage-subtitle");
    assert!(
        bounds(cx, "usage-range").top() >= subtitle.bottom(),
        "the range takes a row of its own under the title"
    );
}
