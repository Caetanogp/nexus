//! A new Codex cloud session on the person's ChatGPT plan, while its machine signs in (design page "Codex", board C1):
//! the card above the composer with Codex's code, OpenAI's page opened once when the code arrives, and "Use Team API
//! instead", which starts the session again on Team API. The words and rules are
//! `crate::cloud::codex_sign_in`'s; the sign-in itself runs in the start (`cloud::project_start`).

use nexus_task::SpawnBoxed;
use std::collections::HashSet;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::PlanUsage;

use super::cloud_view::{card, note_line, title_line};
use super::code_view::CodeView;
use super::plan_probe::Reading;
use super::{View, Workspace, glyph};
use crate::cloud::CloudStart;
use crate::cloud::codex_sign_in::{self as words, Code};
use crate::cloud::waiting::Waiting;
use crate::pages::ui;
use crate::palette::Palette;

/// The code the start of `view` waits on, while its machine signs Codex in.
fn waiting_code(view: &CodeView) -> Option<Code> {
    let start = view.pending.as_ref()?.cloud.as_ref()?;
    let machine = start.run.machine()?;
    let login = crate::machines::get().codex_login(&machine);
    words::shows_card(start.new.agent, start.new.via, login.as_ref())
        .then(|| words::waiting_code(login.as_ref()))
        .flatten()
}

/// When the first message of `view` goes: once Codex is signed in while its code waits, else once the machine is ready.
pub(super) fn sends_when(view: &CodeView) -> &'static str {
    match waiting_code(view) {
        Some(_) => words::SENDS_WHEN_SIGNED_IN,
        None => crate::cloud::words::SENDS_WHEN_READY,
    }
}

/// The ChatGPT account this computer's Codex is signed in to, for the card to name.
fn codex_email(reading: Option<&Reading>) -> Option<String> {
    let plans: &[PlanUsage] = reading?.as_deref().ok()?;
    plans
        .iter()
        .find(|plan| plan.agent == SessionAgent::Codex && plan.account.is_none() && plan.signed_in)
        .and_then(|plan| plan.email.clone())
}

/// The codes whose page opened already: each code opens OpenAI's page once.
#[derive(Default)]
pub(super) struct OpenedPages(HashSet<String>);

impl OpenedPages {
    /// Opens OpenAI's page when `view` shows a code it did not open for. Called whenever the machines change.
    pub(super) fn open_once(&mut self, view: &View, cx: &mut App) {
        let View::Code(view) = view else { return };
        let Some(code) = waiting_code(view) else { return };
        if self.first(&code) {
            crate::external_link::open(&code.link, cx);
        }
    }

    fn first(&mut self, code: &Code) -> bool {
        self.0.insert(code.code.clone())
    }
}

/// C1: the code to enter, Copy, the expiry, "Use Team API instead" and "Open the page again". None while no code waits.
pub(super) fn render(
    view: &CodeView,
    plans: Option<&Reading>,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let code = waiting_code(view)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
    let on_team_api = cx.listener(|this, _, window, cx| {
        let View::Code(view) = &mut this.view else { return };
        let Some((draft, start)) = restart_on_team_api(view) else {
            return;
        };
        this.run_cloud_start(draft, start, window, cx);
        cx.notify();
    });
    Some(sign_in_card(code, codex_email(plans).as_deref(), now, palette, on_team_api).into_any_element())
}

fn sign_in_card(
    code: Code,
    email: Option<&str>,
    now: i64,
    palette: Palette,
    on_team_api: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let copy = code.code.clone();
    let link = code.link;
    let head = h_flex()
        .gap(px(10.))
        .items_start()
        .child(div().flex_none().child(glyph(Lucide::KeyRound, palette.icon)))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .gap(px(2.))
                .child(title_line(words::TITLE, palette))
                .child(note_line(words::note(email), palette).debug_selector(|| "codex-sign-in-note".into())),
        );
    let line = h_flex()
        .flex_wrap()
        .gap(px(12.))
        .items_center()
        .pl(px(26.))
        .child(
            div()
                .flex_none()
                .debug_selector(|| "codex-sign-in-code".into())
                .font_family(ui::MONO)
                .text_size(px(20.))
                .text_color(palette.strong)
                .child(code.code),
        )
        .child(
            ui::button("codex-copy", words::COPY, palette)
                .debug_selector(|| "codex-copy".into())
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
        )
        .child(
            note_line(words::expires_line(code.expires_at, now), palette)
                .flex_none()
                .debug_selector(|| "codex-sign-in-expiry".into()),
        );
    let actions = h_flex()
        .flex_wrap()
        .gap(px(8.))
        .justify_end()
        .child(
            ui::ghost_button("codex-team-api", words::TEAM_API, palette)
                .debug_selector(|| "codex-team-api".into())
                .on_click(on_team_api),
        )
        .child(
            ui::button("codex-open-again", words::OPEN_AGAIN, palette)
                .debug_selector(|| "codex-open-again".into())
                .on_click(move |_, _, cx| crate::external_link::open(&link, cx)),
        );
    card(palette)
        .debug_selector(|| "codex-sign-in-card".into())
        .child(head)
        .child(line)
        .child(actions)
}

/// "Use Team API instead": the start of `view` ends and its machine goes. Answers the draft and the same messages as a
/// new start on Team API, to run in the same view.
fn restart_on_team_api(view: &mut CodeView) -> Option<(String, CloudStart)> {
    let pending = view.pending.as_mut()?;
    let old = pending.cloud.clone()?;
    let fresh = team_api_start(&old);
    pending.new.via = Via::Nexus;
    pending.failed = None;
    pending.cloud = Some(fresh.clone());
    // The old start stops at its next look, and its machine is deleted: it ran nothing yet.
    old.waiting.end();
    if let (Some(cloud), Some(machine)) = (crate::cloud::get(), old.run.machine()) {
        crate::code_run::runtime().spawn_boxed(async move {
            let machines = crate::machines::get();
            let end = crate::cloud::words::End::Delete;
            if let Err(error) = crate::cloud::end_session(&machines, &cloud, &machine, end, true).await {
                eprintln!("nexus-desktop-gpui: cloud: the Codex sign-in machine stays: {error}");
            }
        });
    }
    Some((view.id.clone(), fresh))
}

/// `start` again on Team API: a new request, a new run of the same target, and the messages that waited behind it.
fn team_api_start(start: &CloudStart) -> CloudStart {
    let mut new = start.new.clone();
    new.via = Via::Nexus;
    let waiting = Waiting::default();
    for message in start.waiting.take_all() {
        let _ = waiting.push(message);
    }
    let run = match start.run.project_id() {
        Some(project) => crate::cloud::project_start::ProjectRun::new(project),
        None => crate::cloud::run_of(&start.repo),
    };
    CloudStart {
        request_id: uuid::Uuid::new_v4().to_string(),
        repo: start.repo.clone(),
        new,
        waiting,
        run,
        memory: None,
        account: start.account.clone(),
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    use gpui_kit::TestAppContext;

    struct NarrowCard;

    impl Render for NarrowCard {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            let code = Code {
                code: "AAAA-11111".into(),
                link: "https://auth.openai.com/codex/device".into(),
                expires_at: 900_000,
            };
            div().w(px(280.)).child(sign_in_card(
                code,
                Some("a.long.account.name@example.com"),
                0,
                palette,
                |_, _, _| {},
            ))
        }
    }

    #[gpui_kit::test]
    fn instructions_and_controls_fit_a_narrow_sign_in_card(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| NarrowCard);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let card = cx.debug_bounds("codex-sign-in-card").unwrap();
        let note = cx.debug_bounds("codex-sign-in-note").unwrap();
        assert!(note.size.height > px(20.), "the instructions should wrap");
        let code = cx.debug_bounds("codex-sign-in-code").unwrap();
        let copy = cx.debug_bounds("codex-copy").unwrap();
        let expiry = cx.debug_bounds("codex-sign-in-expiry").unwrap();
        let team_api = cx.debug_bounds("codex-team-api").unwrap();
        let open = cx.debug_bounds("codex-open-again").unwrap();
        for bounds in [note, code, copy, expiry, team_api, open] {
            assert!(
                card.left() < bounds.left() && bounds.right() < card.right(),
                "{bounds:?} extends outside {card:?}"
            );
        }
        assert!(expiry.top() > code.bottom(), "the expiry should move to another line");
        assert!(open.top() > team_api.bottom(), "the actions should stack");
    }

    #[test]
    fn team_api_starts_again_on_nexus_with_the_waiting_messages() {
        let new = crate::code_run::NewSession {
            project_id: String::new(),
            agent: SessionAgent::Codex,
            model: None,
            permission_mode: "default".into(),
            effort: None,
            via: Via::Subscription,
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: "Add pagination".into(),
            attachments: Default::default(),
        };
        let old = CloudStart {
            request_id: "r1".into(),
            repo: "acme/api".into(),
            new,
            waiting: Waiting::default(),
            run: crate::cloud::run_of("acme/api"),
            memory: None,
            account: None,
        };
        let _ = old.waiting.push(crate::cloud::waiting::Message {
            text: "and tests".into(),
            ..Default::default()
        });
        let fresh = team_api_start(&old);
        assert_eq!(fresh.new.via, Via::Nexus);
        assert_ne!(fresh.request_id, old.request_id);
        assert_eq!(fresh.new.text, "Add pagination");
        assert_eq!(fresh.waiting.take_all().len(), 1);
        assert!(old.waiting.take_all().is_empty());
    }

    #[test]
    fn each_code_opens_its_page_once() {
        let code = |text: &str| Code {
            code: text.into(),
            link: "https://auth.openai.com/codex/device".into(),
            expires_at: 0,
        };
        let mut opened = OpenedPages::default();
        assert!(opened.first(&code("AAAA-11111")));
        assert!(opened.first(&code("BBBB-22222")));
        assert!(!opened.first(&code("AAAA-11111")));
    }
}
