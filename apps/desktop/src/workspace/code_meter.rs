//! The top bar's context meter: how full the session's context is, as a short bar and its share (`▬ 38%`). The bar
//! shows no money. A click opens the session's facts: the cost (and the running turn's), the context window (used and
//! left), who pays, the agent, model, effort and permissions. It reads the session's summary (`cost_usd`,
//! `context_tokens` and `context_window`, as the agent reports them), as the Nexus app does. The Agents tab has the cost
//! too. A session on the person's plan shows no dollar figure anywhere: its card says the plan pays instead.
//!
//! Context shares use the shared rules; the loaded log supplies estimates, never exact billing figures.
//!
//! A Claude Code session's next turn costs less while its prompt cache is warm, so the tooltip and the card also say
//! how long it stays warm ("Cache warm · 4:12 left", then "Cache cold"), by `nexus_workbench::prompt_cache`'s rules.
//! Codex and the Nexus agent report no cache lifetime and show no timer.

use crate::ui::format::{compact_caps, count, usd_rounded_cents};
use crate::workspace::MenuTrigger;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{PermissionMode, SessionAgent, Via};
use nexus_workbench::prompt_cache::{CacheClock, Warmth, countdown};

use super::TopPanel;
use super::git_panel::popover;
use crate::code::CodeSession;
use crate::palette::Palette;
use crate::workspace::View;
use crate::workspace::Workspace;
use crate::workspace::code_dock::menu_box;

/// How full the context is, 0 to 1, and as a whole percent; none until the agent reports it.
pub(in crate::workspace) fn share(context: Option<(u64, u64)>) -> Option<(f32, u32)> {
    let (tokens, size) = context.filter(|(_, size)| *size > 0)?;
    let share = (tokens as f64 / size as f64).min(1.0);
    Some((share as f32, (share * 100.0).round() as u32))
}

/// The card's line on the prompt cache: "Cache warm · 4:12 left", or "Cache cold"; None without a clock.
pub(super) fn cache_line(clock: &CacheClock, now: i64) -> Option<String> {
    Some(match clock.at(now)? {
        Warmth::Warm { left_ms } => format!("Cache warm · {} left", countdown(left_ms)),
        Warmth::Cold => "Cache cold".into(),
    })
}

/// The same, as a part of the pill's tooltip: "cache warm, 4:12 left", or "cache cold".
fn cache_tip(clock: &CacheClock, now: i64) -> Option<String> {
    Some(match clock.at(now)? {
        Warmth::Warm { left_ms } => format!("cache warm, {} left", countdown(left_ms)),
        Warmth::Cold => "cache cold".into(),
    })
}

/// How long the repaint goes on after the cache goes cold, so the card turns to "Cache cold".
const COLD_REPAINT_MS: i64 = 2_000;

pub(in crate::workspace) fn agent_name(agent: SessionAgent) -> &'static str {
    nexus_workbench::driver::label(agent)
}

/// A mode's name for a session: the agent's own words when the canon defines them (`agents::modes::mode_words`).
pub(in crate::workspace) fn permissions(agent: SessionAgent, mode: PermissionMode) -> &'static str {
    crate::agents::modes::mode_words(agent, mode).0
}

impl Workspace {
    fn toggle_meter(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.overlay.code_top() {
            Some(TopPanel::Meter(open)) if open == id => {
                self.overlay.close_code_top();
            }
            _ => self.open_overlay(Overlay::CodeTop(TopPanel::Meter(id.to_string()))),
        }
        cx.notify();
    }

    /// The prompt cache clock of `session`, while its transcript is the one read.
    fn cache_clock(&self, session: &CodeSession) -> Option<CacheClock> {
        match &self.view {
            View::Code(view) if view.id == session.id && view.loaded => Some(view.cache),
            _ => None,
        }
    }

    /// The meter's card is open on a session whose cache clock still counts down (or just went cold): the working
    /// tick repaints it each second. The tooltip reads the clock when it opens, so it needs no repaint.
    pub(in crate::workspace) fn cache_clock_ticking(&self) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        matches!(self.overlay.code_top(), Some(TopPanel::Meter(id)) if *id == view.id)
            && view
                .cache
                .cold_at()
                .is_some_and(|cold| crate::code::now_ms() < cold + COLD_REPAINT_MS)
    }

    /// Whether the open session shows dollar figures: not on the person's plan, whose usage the composer's gauge shows.
    pub(in crate::workspace) fn shows_usd(&self) -> bool {
        !self.code_session().is_some_and(|session| session.plan_billed())
    }

    /// The running turn's cost so far ("$0.42 this turn"), for the card, while a turn of `session` runs.
    fn turn_cost_line(&self, session: &CodeSession) -> Option<String> {
        match &self.view {
            View::Code(view) if view.id == session.id && self.code_running() => {
                view.turn_cost.filter(|cost| *cost > 0.)
            }
            _ => None,
        }
        .map(|cost| format!("{} this turn", usd_rounded_cents(cost)))
    }

    /// The pill, with its card under it while open. A tight bar leaves out the share's words (`with_percent`); the bar
    /// and the tooltip keep it.
    pub(super) fn render_meter(
        &self,
        session: &CodeSession,
        with_percent: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = matches!(self.overlay.code_top(), Some(TopPanel::Meter(id)) if *id == session.id);
        let share = share(session.context);
        let id = session.id.clone();
        let tip = meter_tip(share, session.plan_billed());
        let clock = self.cache_clock(session);
        let pill = h_flex()
            .id("code-meter")
            .debug_selector(|| "code-meter".into())
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(6.))
            .when(open, |pill| pill.bg(palette.selected))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .when(!open, |pill| {
                pill.tooltip(move |window, cx| {
                    // Read when the tooltip opens, so the time left is current without a repaint.
                    let tip: SharedString = match clock.and_then(|clock| cache_tip(&clock, crate::code::now_ms())) {
                        Some(cache) => format!("{tip} · {cache}").into(),
                        None => tip.clone().into(),
                    };
                    Tooltip::new(tip).build(window, cx)
                })
            })
            .menu_trigger(
                open,
                cx,
                {
                    let id = id.clone();
                    move |this| matches!(this.overlay.code_top(), Some(TopPanel::Meter(open)) if *open == id)
                },
                move |this, _, cx| this.toggle_meter(&id, cx),
            )
            .child(meter_bar(
                share.map_or(0., |(share, _)| share),
                px(METER_WIDTH),
                palette,
            ))
            .children(meter_words(share).filter(|_| with_percent));
        div()
            .relative()
            .child(pill)
            .when(open, |meter| meter.child(self.render_meter_card(session, palette, cx)))
            .into_any_element()
    }

    fn render_meter_card(&self, session: &CodeSession, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let head = |title: &'static str, value: String| {
            h_flex()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .text_color(palette.foreground)
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(
                    div()
                        .font_family("monospace")
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(value),
                )
        };
        let quiet = |text: String| div().text_size(px(12.)).text_color(palette.faint).child(text);
        let model = session
            .model
            .as_deref()
            .map(|model| model[model.rfind('/').map_or(0, |at| at + 1)..].to_string())
            .unwrap_or_else(|| "Organization default".into());
        let facts = [
            (
                "Who pays",
                if session.saved_provider {
                    match session.agent {
                        SessionAgent::Opencode => "Your model server",
                        _ => "Your API key",
                    }
                    .to_string()
                } else {
                    match session.via {
                        Via::Subscription => crate::pages::subscriptions::plan_payer(session.agent),
                        Via::Nexus => "Nexus Gateway · API".to_string(),
                    }
                },
            ),
            ("Agent", agent_name(session.agent).to_string()),
            ("Model", model),
            (
                "Effort",
                session
                    .effort
                    .map_or("Default".into(), |effort| effort.as_str().to_string()),
            ),
            ("Permissions", permissions(session.agent, session.mode).to_string()),
        ];
        let mut card = menu_box("code-meter-card", 320., palette)
            .p(px(12.))
            .gap(px(12.))
            .text_size(px(13.))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if matches!(this.overlay.code_top(), Some(TopPanel::Meter(_))) {
                    this.overlay.close_code_top();
                    cx.notify();
                }
            }))
            .when(session.plan_billed(), |card| {
                card.child(quiet(
                    "Your plan pays for this session. The usage gauge by the composer shows how much of it is left."
                        .into(),
                ))
            })
            .when(!session.plan_billed(), |card| {
                card.child(
                    v_flex()
                        .gap(px(4.))
                        .child(head("Cost", usd_rounded_cents(session.cost_usd)))
                        .children(self.turn_cost_line(session).map(quiet))
                        .child(quiet(if session.saved_provider {
                            "The saved provider handles billing. This session sends no usage to Nexus Gateway.".into()
                        } else if session.via == Via::Subscription {
                            "Your plan pays for model calls; this is the agent's estimate.".into()
                        } else {
                            "Reported by the agent. Gateway billing is in Usage.".into()
                        })),
                )
            });
        card = match (session.context, share(session.context)) {
            (Some((tokens, size)), Some((share, percent))) => card.child(
                v_flex()
                    .gap(px(6.))
                    .child(head(
                        "Context window",
                        format!("{} of {} tokens ({percent}%)", compact_caps(tokens), compact_caps(size)),
                    ))
                    .child(meter_bar(share, relative(1.), palette).h(px(6.)))
                    .child(quiet(format!(
                        "{} used · {} left",
                        count(tokens),
                        count(size.saturating_sub(tokens))
                    ))),
            ),
            _ => card.child(quiet("The agent has not reported context usage.".into())),
        };
        if let Some(line) = self
            .cache_clock(session)
            .and_then(|clock| cache_line(&clock, crate::code::now_ms()))
        {
            card = card.child(
                div()
                    .id("code-meter-cache")
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .tooltip(|window, cx| {
                        Tooltip::new("The next turn costs less while the prompt cache is warm.").build(window, cx)
                    })
                    .child(line),
            );
        }
        if let (Some((tokens, _)), crate::workspace::View::Code(view)) = (session.context, &self.view)
            && view.id == session.id
            && view.loaded
        {
            let parts = view.context_estimate.parts(tokens);
            card = card.child(
                v_flex()
                    .gap(px(6.))
                    .child(quiet(if view.more {
                        "Estimated from loaded history. Load older messages for more detail.".into()
                    } else if view.context_estimate.since_compaction {
                        "Estimated since the last compaction or clear.".into()
                    } else {
                        "Estimated from this session's messages and tool calls.".into()
                    }))
                    .children(parts.into_iter().map(|part| {
                        h_flex()
                            .justify_between()
                            .gap(px(12.))
                            .text_size(px(12.))
                            .child(div().flex_1().text_color(palette.muted).child(part.label))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(palette.foreground)
                                    .child(count(part.tokens)),
                            )
                    })),
            );
        }
        card = card.child(
            v_flex()
                .gap(px(6.))
                .text_size(px(12.))
                .children(facts.into_iter().map(|(term, value)| {
                    h_flex()
                        .justify_between()
                        .gap(px(12.))
                        .child(div().flex_none().text_color(palette.muted).child(term))
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(palette.foreground)
                                .child(value),
                        )
                })),
        );
        popover(card, palette)
    }
}

/// The bar's track width in the top bar.
pub(in crate::workspace) const METER_WIDTH: f32 = 24.;

/// The pill's words: the share, "38%"; None until the agent reports its context.
pub(in crate::workspace) fn meter_words(share: Option<(f32, u32)>) -> Option<String> {
    share.map(|(_, percent)| format!("{percent}%"))
}

/// The pill's tooltip, before the cache's part: what the bar measures. A session on the person's plan (`plan`) names no
/// cost: its dollar figure is only an API-price estimate the plan does not charge.
fn meter_tip(share: Option<(f32, u32)>, plan: bool) -> String {
    let context = match share {
        Some((_, percent)) => format!("Context {percent}% full"),
        None => "Context not reported yet".into(),
    };
    if plan {
        format!("{context} · your plan pays for this session · click for details")
    } else {
        format!("{context} · click for cost and details")
    }
}

/// A track with its filled share: at least a sliver, so a fresh session's bar still reads as one.
fn meter_bar(share: f32, width: impl Into<Length>, palette: Palette) -> Div {
    div()
        .w(width.into())
        .h(px(4.))
        .rounded(px(2.))
        .bg(palette.selected)
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .bg(palette.muted)
                .w(relative(share.max(0.02))),
        )
}

#[cfg(test)]
mod tests {
    use super::{cache_line, cache_tip, meter_tip, meter_words, share};
    use crate::code::Transcript;
    use nexus_workbench::event::{CacheWrites, WbEvent};
    use nexus_workbench::prompt_cache::{FIVE_MINUTES_MS, ONE_HOUR_MS};

    fn usage(read: u64, writes: Option<CacheWrites>) -> WbEvent {
        WbEvent::Usage {
            model: "m".into(),
            input_tokens: 10,
            output_tokens: 20,
            cache_read_tokens: read,
            cache_write_tokens: writes.map_or(0, |w| w.five_minute_tokens + w.one_hour_tokens),
            cache_writes: writes,
            cost_usd: 0.01,
            parent: None,
        }
    }

    #[test]
    fn a_claude_session_shows_how_long_its_cache_stays_warm() {
        let start = 1_000_000;
        let five = Some(CacheWrites {
            five_minute_tokens: 4_000,
            one_hour_tokens: 0,
        });
        let read = Transcript::of(vec![(1, start, usage(0, five))]);
        assert_eq!(
            cache_line(&read.cache, start + 48_000).as_deref(),
            Some("Cache warm · 4:12 left")
        );
        assert_eq!(
            cache_tip(&read.cache, start + 48_000).as_deref(),
            Some("cache warm, 4:12 left")
        );
        assert_eq!(
            cache_line(&read.cache, start + FIVE_MINUTES_MS).as_deref(),
            Some("Cache cold")
        );
        let hour = Some(CacheWrites {
            five_minute_tokens: 0,
            one_hour_tokens: 4_000,
        });
        let read = Transcript::of(vec![(1, start, usage(0, hour)), (2, start + 1_000, usage(4_000, hour))]);
        assert_eq!(
            cache_line(&read.cache, start + 1_000).as_deref(),
            Some("Cache warm · 60:00 left")
        );
        assert_eq!(
            cache_line(&read.cache, start + 1_000 + ONE_HOUR_MS).as_deref(),
            Some("Cache cold")
        );
    }

    #[test]
    fn codex_usage_shows_no_timer() {
        // Codex reports cached input, but no cache lifetime.
        let read = Transcript::of(vec![(1, 1_000_000, usage(11_520, None))]);
        assert_eq!(cache_line(&read.cache, 1_000_000), None);
        assert_eq!(cache_tip(&read.cache, 1_000_000), None);
    }

    #[test]
    fn the_pill_says_the_context_share_and_no_money() {
        assert_eq!(meter_words(share(Some((76_000, 200_000)))).as_deref(), Some("38%"));
        assert_eq!(meter_words(None), None);
        assert_eq!(
            meter_tip(share(Some((76_000, 200_000))), false),
            "Context 38% full · click for cost and details"
        );
        assert_eq!(
            meter_tip(None, false),
            "Context not reported yet · click for cost and details"
        );
        for tip in [meter_tip(None, false), meter_tip(share(Some((1, 2))), false)] {
            assert!(!tip.contains('$'), "{tip}");
        }
    }

    #[test]
    fn a_plan_session_meters_its_context_not_dollars() {
        assert_eq!(
            meter_tip(share(Some((38_000, 100_000))), true),
            "Context 38% full · your plan pays for this session · click for details"
        );
        assert_eq!(
            meter_tip(None, true),
            "Context not reported yet · your plan pays for this session · click for details"
        );
        for tip in [meter_tip(None, true), meter_tip(share(Some((1, 2))), true)] {
            assert!(!tip.contains('$') && !tip.contains("cost"), "{tip}");
        }
    }

    #[test]
    fn the_share_is_rounded_and_capped() {
        assert_eq!(share(None), None);
        assert_eq!(share(Some((10, 0))), None);
        assert_eq!(share(Some((76_000, 200_000))), Some((0.38, 38)));
        assert_eq!(share(Some((300_000, 200_000))).map(|(_, percent)| percent), Some(100));
    }
}
