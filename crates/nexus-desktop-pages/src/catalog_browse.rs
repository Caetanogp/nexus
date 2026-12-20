//! Settings › Skills › Browse: the public catalog inside the app. People find setups, MCP servers, themes and bots that
//! others published at `<site>/<handle>/<item>`, in the order Nexus UI's Explore page uses: the week's staff picks,
//! the most installed, then new and updated. A kind filter and a search narrow it to one list.
//!
//! Every read is public and needs no sign-in, so a person without an account still browses. Without one, the page
//! reads only once the person presses Show the catalog, filters or searches:
//! - `GET /v1/showcase`: the week's staff picks. A Gateway with the showcase off answers 404, and the section is left out.
//! - `GET /v1/catalog?sort&kind&q&limit&cursor`: a page of public items. A Gateway without the catalog answers 404.
//!
//! Opening an item hands its install link (`nexus://install/<handle>/<item>`) to Bring your setup, the same path a link
//! from the web takes (`import_setup_install.rs`): the same sheet says what adding it does, who published it and its
//! trust mark, and Add to Nexus records the install and saves the pinned version.

use nexus_task::SpawnBoxed;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use serde_json::Value;

use super::{Ctx, DeviceCtx, Load, PageId};

pub const NATIVE: bool = true;

/// Cards one read asks for, and how many one Explore section shows.
pub(crate) const PAGE: usize = 24;
pub(crate) const ROW: usize = 6;
/// Below this many distinct items, "Most installed" and "New and updated" would only repeat each other: Explore then
/// shows the picks and one list of everything else (Nexus UI's `SMALL_CATALOG`).
pub(crate) const SMALL_CATALOG: usize = ROW * 2;
/// How long typing must pause before the search is sent.
const SEARCH_PAUSE: Duration = Duration::from_millis(300);

pub fn build(device: DeviceCtx, account: Option<Ctx>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let reader = public_reader(&device.gateway_url);
    Some(cx.new(|cx| BrowsePage::new(device, account, reader, window, cx)).into())
}

/// A kind of item, as the filter offers it. None is every kind.
pub(crate) const KINDS: [(Option<&str>, &str); 5] = [
    (None, "All"),
    (Some("setup"), "Setups"),
    (Some("mcp"), "MCP servers"),
    (Some("theme"), "Themes"),
    (Some("bot"), "Bots"),
];

/// One item as a list shows it (`Card` in Gateway's `catalog`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Card {
    pub handle: String,
    pub slug: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub trust: String,
    /// Null below the count Gateway shows publicly.
    pub installs: Option<i64>,
    /// A staff pick's note.
    pub note: Option<String>,
}

impl Card {
    pub(crate) fn of(value: &Value) -> Option<Card> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let card = Card {
            handle: text("handle"),
            slug: text("slug"),
            kind: text("kind"),
            title: text("title"),
            summary: text("summary"),
            trust: text("trust"),
            installs: value.get("installs").and_then(Value::as_i64),
            note: Some(text("note")).filter(|note| !note.is_empty()),
        };
        let usable = !card.handle.is_empty() && !card.slug.is_empty() && !card.title.is_empty();
        usable.then_some(card)
    }

    /// `maya/review-kit`: one item across every list.
    pub(crate) fn key(&self) -> String {
        format!("{}/{}", self.handle, self.slug)
    }

    /// The install link Bring your setup opens, as the web's "Open in desktop app" writes it.
    pub(crate) fn install_link(&self) -> String {
        format!(
            "{}://install/{}/{}",
            nexus_desktop_core::links::SCHEME,
            self.handle,
            self.slug
        )
    }

    /// What a row says under the title: who published it, and how many installed it once that is public.
    pub(crate) fn byline(&self) -> String {
        let mut line = format!("By {}", self.handle);
        if let Some(count) = self.installs.filter(|count| *count > 0) {
            line.push_str(" · ");
            line.push_str(&installs(count));
        }
        line
    }
}

/// The cards of a list answer (`{ "items": [...] }`); a malformed one is left out.
pub(crate) fn cards(value: &Value) -> Vec<Card> {
    value
        .get("items")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Card::of).collect())
        .unwrap_or_default()
}

/// A rounded install count, as the public sees it: "1 install", "48 installs", "1.2k installs", "3M installs".
pub(crate) fn installs(count: i64) -> String {
    let number = match count {
        ..1_000 => count.to_string(),
        1_000..1_000_000 => compact(count as f64 / 1_000.0, "k"),
        _ => compact(count as f64 / 1_000_000.0, "M"),
    };
    let noun = if count == 1 { "install" } else { "installs" };
    format!("{number} {noun}")
}

fn compact(value: f64, unit: &str) -> String {
    if value >= 10.0 {
        format!("{}{unit}", value.floor() as i64)
    } else {
        let tenths = (value * 10.0).floor() / 10.0;
        let text = format!("{tenths:.1}");
        format!("{}{unit}", text.trim_end_matches(".0"))
    }
}

/// The trust mark a row and the item sheet show. Community items show none.
pub(crate) fn trust_mark(trust: &str) -> Option<&'static str> {
    match trust {
        "nexus" => Some("Nexus"),
        "verified" => Some("Verified"),
        _ => None,
    }
}

/// One Explore section.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Section {
    pub title: &'static str,
    pub cards: Vec<Card>,
}

/// Explore's sections from its three reads, empty ones left out. An item shows once: picks first, then most installed,
/// then new and updated, each skipping what an earlier section shows. A small catalog shows the picks and then one list
/// of everything else, most installed first.
pub(crate) fn sections(picks: Vec<Card>, popular: Vec<Card>, newest: Vec<Card>) -> Vec<Section> {
    let distinct: BTreeSet<String> = picks.iter().chain(&popular).chain(&newest).map(Card::key).collect();
    let mut shown: BTreeSet<String> = picks.iter().map(Card::key).collect();
    let mut fresh = |list: Vec<Card>, limit: usize| -> Vec<Card> {
        // `insert` is false for a key already shown, here or in an earlier section.
        list.into_iter()
            .filter(|card| shown.insert(card.key()))
            .take(limit)
            .collect()
    };
    let mut out = vec![Section {
        title: "Staff picks",
        cards: picks,
    }];
    if distinct.len() < SMALL_CATALOG {
        let rest: Vec<Card> = popular.into_iter().chain(newest).collect();
        out.push(Section {
            title: "Everything",
            cards: fresh(rest, usize::MAX),
        });
    } else {
        out.push(Section {
            title: "Most installed",
            cards: fresh(popular, ROW),
        });
        out.push(Section {
            title: "New and updated",
            cards: fresh(newest, ROW),
        });
    }
    out.retain(|section| !section.cards.is_empty());
    out
}

/// Kinds newer than the first catalog, each probed once: a Gateway that refuses one leaves its filter out.
pub(crate) const NEWER_KINDS: [&str; 1] = ["mcp"];

/// The filter's kinds, without the ones this Gateway refused.
pub(crate) fn offered_kinds(off: &BTreeSet<&'static str>) -> Vec<(Option<&'static str>, &'static str)> {
    KINDS
        .into_iter()
        .filter(|(kind, _)| kind.is_none_or(|kind| !off.contains(kind)))
        .collect()
}

/// The cheapest read that tells whether Gateway knows `kind`.
pub(crate) fn kind_probe(kind: &str) -> String {
    format!("{}?kind={kind}&limit=1", nexus_client::profile::CATALOG)
}

/// The catalog read for a kind and a search, at `cursor` when it continues a list.
pub(crate) fn list_path(sort: &str, kind: Option<&str>, search: &str, cursor: Option<&str>) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("sort", sort);
    if let Some(kind) = kind {
        query.append_pair("kind", kind);
    }
    let search = search.trim();
    if !search.is_empty() {
        let search: String = search.chars().take(100).collect();
        query.append_pair("q", &search);
    }
    query.append_pair("limit", &PAGE.to_string());
    if let Some(cursor) = cursor {
        query.append_pair("cursor", cursor);
    }
    format!("{}?{}", nexus_client::profile::CATALOG, query.finish())
}

/// Why a read failed, in the words the page uses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Problem {
    /// This Gateway has no catalog (404): an older or self-hosted one.
    Off,
    /// Nexus could not be reached.
    Offline,
    /// Gateway refused the query (400): an older Gateway that does not know a kind yet.
    Refused(String),
    /// Gateway answered with another error.
    Said(String),
}

impl Problem {
    pub(crate) fn of(error: &nexus_client::Error) -> Problem {
        match error {
            nexus_client::Error::Core(core) if core.status == 404 => Problem::Off,
            nexus_client::Error::Core(core) if core.status == 400 => Problem::Refused(core.message.clone()),
            nexus_client::Error::Core(core) => Problem::Said(core.message.clone()),
            nexus_client::Error::Transport(_) => Problem::Offline,
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Problem::Off => "This Gateway has no catalog yet.".into(),
            Problem::Offline => "Nexus could not be reached. Check your connection and try again.".into(),
            Problem::Refused(message) | Problem::Said(message) => message.clone(),
        }
    }
}

pub(crate) type Answer = Result<Value, Problem>;
/// A public read of Gateway: no credential, answered on the UI thread.
pub(crate) type Reader = Rc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Answer>>>>;

/// Reads `path` on Gateway at `gateway_url` with no credential, on the app's shared runtime.
fn public_reader(gateway_url: &str) -> Reader {
    let mut options = nexus_client::ClientOptions::new(gateway_url);
    options.timeout = Duration::from_secs(15);
    options.client = Some(format!("desktop/{}", env!("CARGO_PKG_VERSION")));
    let client = nexus_client::Client::new(options);
    Rc::new(move |path: String| {
        let client = client.clone();
        let (answer, answered) = futures::channel::oneshot::channel();
        crate::services::runtime::runtime().spawn_boxed(async move {
            let _ = answer.send(client.get(&path).await.map_err(|error| Problem::of(&error)));
        });
        Box::pin(async move { answered.await.unwrap_or(Err(Problem::Offline)) })
    })
}

/// What the page shows under its filters.
#[derive(Debug, Clone)]
pub(crate) enum Shown {
    /// Without an account, nothing is read until the person asks: the account-free workspace sends Gateway nothing on
    /// its own.
    Idle,
    /// No kind and no search: the Explore sections.
    Explore(Load<Vec<Section>>),
    /// A kind or a search: one list, most installed first.
    Results {
        cards: Load<Vec<Card>>,
        next: Option<String>,
        more: bool,
        /// A failed "Show more", under the list.
        more_failed: Option<String>,
    },
}

pub(crate) struct BrowsePage {
    pub(crate) device: DeviceCtx,
    pub(crate) account: Option<Ctx>,
    reader: Reader,
    pub(crate) kind: Option<&'static str>,
    /// Kinds this Gateway refused (an older Gateway): their filter is left out.
    pub(crate) kinds_off: BTreeSet<&'static str>,
    pub(crate) search: Entity<InputState>,
    pub(crate) shown: Shown,
    /// Bumped on each new read, so an older answer is dropped.
    epoch: u64,
    _search: Subscription,
}

impl BrowsePage {
    pub(crate) fn new(
        device: DeviceCtx,
        account: Option<Ctx>,
        reader: Reader,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the catalog"));
        let subscription = cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.search_soon(cx),
            InputEvent::PressEnter { .. } => this.load(cx),
            _ => {}
        });
        let mut page = BrowsePage {
            device,
            account,
            reader,
            kind: None,
            kinds_off: BTreeSet::new(),
            search,
            shown: Shown::Idle,
            epoch: 0,
            _search: subscription,
        };
        if page.account.is_some() {
            page.load(cx);
        }
        page
    }

    pub(crate) fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_string()
    }

    pub(crate) fn pick_kind(&mut self, kind: Option<&'static str>, cx: &mut Context<Self>) {
        if self.kind != kind {
            self.kind = kind;
            self.load(cx);
        }
    }

    /// Wait for typing to pause, then search.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_PAUSE).await;
            this.update(cx, |this, cx| {
                if this.epoch == epoch {
                    this.load(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Read what the filters show, from the start.
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        let query = self.query(cx);
        if self.kind.is_none() && query.is_empty() {
            self.shown = Shown::Explore(Load::Loading);
            let reads = [
                (self.reader)(nexus_client::profile::SHOWCASE.into()),
                (self.reader)(list_path("installs", None, "", None)),
                (self.reader)(list_path("recent", None, "", None)),
            ];
            let probes: Vec<_> = NEWER_KINDS
                .into_iter()
                .map(|kind| {
                    let read = (self.reader)(kind_probe(kind));
                    async move { (kind, read.await) }
                })
                .collect();
            cx.spawn(async move |this, cx| {
                let (answers, probed) =
                    futures::future::join(futures::future::join_all(reads), futures::future::join_all(probes)).await;
                let [picks, popular, newest] = answers
                    .try_into()
                    .unwrap_or_else(|_| [Err(Problem::Offline), Err(Problem::Offline), Err(Problem::Offline)]);
                this.update(cx, |this, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    for (kind, answer) in probed {
                        if matches!(answer, Err(Problem::Refused(_))) {
                            this.kinds_off.insert(kind);
                        }
                    }
                    this.shown = Shown::Explore(explore(picks, popular, newest));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        } else {
            self.shown = Shown::Results {
                cards: Load::Loading,
                next: None,
                more: false,
                more_failed: None,
            };
            let read = (self.reader)(list_path("installs", self.kind, &query, None));
            cx.spawn(async move |this, cx| {
                let answer = read.await;
                this.update(cx, |this, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    if let (Err(Problem::Refused(_)), Some(kind)) = (&answer, this.kind) {
                        // An older Gateway that does not know this kind: leave its filter out and show everything.
                        this.kinds_off.insert(kind);
                        this.kind = None;
                        this.load(cx);
                        return;
                    }
                    this.shown = match answer {
                        Ok(value) => Shown::Results {
                            cards: Load::Ready(cards(&value)),
                            next: next_cursor(&value),
                            more: false,
                            more_failed: None,
                        },
                        Err(problem) => Shown::Results {
                            cards: Load::Failed(problem.text().into()),
                            next: None,
                            more: false,
                            more_failed: None,
                        },
                    };
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// The next page of a list.
    pub(crate) fn show_more(&mut self, cx: &mut Context<Self>) {
        let Shown::Results {
            cards: Load::Ready(_),
            next: Some(cursor),
            more: false,
            ..
        } = &self.shown
        else {
            return;
        };
        let read = (self.reader)(list_path("installs", self.kind, &self.query(cx), Some(cursor)));
        if let Shown::Results { more, more_failed, .. } = &mut self.shown {
            *more = true;
            *more_failed = None;
        }
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let answer = read.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                if let Shown::Results {
                    cards: Load::Ready(list),
                    next,
                    more,
                    more_failed,
                } = &mut this.shown
                {
                    *more = false;
                    match answer {
                        Ok(value) => {
                            let known: BTreeSet<String> = list.iter().map(Card::key).collect();
                            list.extend(cards(&value).into_iter().filter(|card| !known.contains(&card.key())));
                            *next = next_cursor(&value);
                        }
                        Err(problem) => *more_failed = Some(problem.text()),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Open an item's sheet: Bring your setup takes its install link, as it takes one from the web.
    pub(crate) fn open(&self, card: &Card, window: &mut Window, cx: &mut App) {
        super::import_setup_install::hand_over_from_browse(&card.install_link(), cx);
        (self.device.navigate)(PageId::ImportSetup, window, cx);
    }
}

fn next_cursor(value: &Value) -> Option<String> {
    value
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty())
        .map(str::to_string)
}

/// Explore from its three reads. Picks are optional (the showcase may be off); it fails only when both lists fail.
pub(crate) fn explore(picks: Answer, popular: Answer, newest: Answer) -> Load<Vec<Section>> {
    if let (Err(problem), Err(_)) = (&popular, &newest) {
        return Load::Failed(problem.text().into());
    }
    let list = |answer: Answer| answer.map(|value| cards(&value)).unwrap_or_default();
    Load::Ready(sections(list(picks), list(popular), list(newest)))
}

#[cfg(test)]
#[path = "catalog_browse_tests.rs"]
mod tests;
