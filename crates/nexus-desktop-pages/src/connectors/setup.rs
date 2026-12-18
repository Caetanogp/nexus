//! First-run onboarding's Connect step: a short list of the tools a new person can connect now. It is the connectors
//! page ([`ConnectorsPage`]) in its short form: the same catalogue, connections and Connect (`row_end`), with a few rows
//! and no open row. Which rows show, and in which order, is [`setup_cards`].

use super::*;

/// The connectors a new person most likely has, in the order the step lists them. Others follow by name.
pub(super) const PREFERRED: [&str; 7] = [
    "github",
    "slack",
    "gmail",
    "google-drive",
    "linear",
    "google-calendar",
    "notion",
];

/// The most rows the step shows. The rest are in Settings.
pub(super) const MAX_ROWS: usize = 6;

/// What the step says when this person cannot connect an account of their own.
pub(super) const CANNOT_CONNECT: &str =
    "You can't connect accounts yourself here. Ask an owner or admin, or skip this step.";

/// What the step says when no connector is left to offer.
pub(super) const NOTHING_TO_OFFER: &str = "Nothing is ready to connect yet. You can add tools later in Settings.";

/// What the step says when the organization keeps its connectors off for this person.
pub(super) const NOT_TURNED_ON: &str =
    "Your organization has not turned these tools on for you. Ask an owner or admin, or skip this step.";

/// The one line for a step with no row: the organization's choice when some connector is kept off for this person
/// (they can ask who decides), else that there is nothing to connect yet.
pub(super) fn empty_line(connectors: &[Connector]) -> &'static str {
    let refused = connectors
        .iter()
        .any(|connector| connector.offered && connector.usable == Access::Unavailable);
    if refused { NOT_TURNED_ON } else { NOTHING_TO_OFFER }
}

/// A connector's place in the list: its place in [`PREFERRED`], or after them all.
fn preference(name: &str) -> usize {
    PREFERRED
        .iter()
        .position(|preferred| *preferred == name)
        .unwrap_or(PREFERRED.len())
}

/// Whether a card belongs in the step: a connector this person may use and connect their own account to, in the browser
/// (the row's Connect), or one they have connected already (the row reads Connected). A key form needs the open row of
/// Settings, so it stays there.
fn offered(card: &Card, rights: Rights) -> bool {
    let connector = &card.connector;
    connector.offered
        && connector.usable == Access::Usable
        && rights.own
        && connector.connects.iter().any(|scope| scope == "user")
        && (!card.mine.is_empty() || quick_connect(card, rights))
}

/// The rows of the step, in order: the most common tools first, at most [`MAX_ROWS`].
pub(super) fn setup_cards(connectors: &[Connector], connections: &[Connection], rights: Rights) -> Vec<Card> {
    let mine: Vec<Connection> = connections
        .iter()
        .filter(|item| item.scope == "user")
        .cloned()
        .collect();
    let mut cards: Vec<Card> = connectors
        .iter()
        .map(|connector| card(connector, &mine, None, rights))
        .filter(|card| offered(card, rights))
        .collect();
    cards.sort_by_key(|card| (preference(&card.connector.name), card.name.to_lowercase()));
    cards.truncate(MAX_ROWS);
    cards
}

impl ConnectorsPage {
    /// The step's list. A row is the connector's mark, its name and what agents can do with it, and Connect or
    /// Connected. Nothing here is required: the step's own Continue and Skip leave it.
    pub(super) fn render_setup_rows(&mut self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let list = v_flex().w_full();
        let rights = match &self.me {
            Load::Loading => return list.child(ui::skeleton(3, palette)),
            Load::Failed(error) => return list.child(ui::failed(error.clone(), palette)),
            Load::Ready(rights) => *rights,
        };
        if !rights.own {
            return list.child(ui::note(CANNOT_CONNECT, palette));
        }
        let connectors = match &self.catalog {
            Load::Failed(error) => {
                return list.child(ui::failed(
                    format!("The connectors could not be loaded: {error}"),
                    palette,
                ));
            }
            Load::Ready(connectors) if !matches!(self.connections, Load::Loading) => connectors,
            _ => return list.child(ui::skeleton(3, palette)),
        };
        let connections: &[Connection] = match &self.connections {
            Load::Ready(list) => list,
            _ => &[],
        };
        let cards = setup_cards(connectors, connections, rights);
        if cards.is_empty() {
            return list.child(ui::note(empty_line(connectors), palette));
        }
        let count = cards.len();
        let rows: Vec<Option<AnyElement>> = cards
            .iter()
            .enumerate()
            .map(|(ix, card)| {
                let edge = ui::CardEdge::of(ix, count);
                let end = self.row_end(card, rights, false, palette, cx);
                Some(
                    ui::card_edge(ui::card_row(), edge)
                        .child(service_tile(&card.name, palette))
                        .child(
                            ui::two_lines(card.name.clone(), card.line.clone(), palette)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(end)
                        .into_any_element(),
                )
            })
            .collect();
        let mut list = list.child(ui::group(rows, palette));
        // The last Connect's line ("Approve it at … in your browser"), or its refusal.
        if let Some((connector, result)) = &self.notice
            && cards.iter().any(|card| &card.connector.name == connector)
        {
            list = list.child(div().mt(px(12.)).child(notice_line(result, palette)));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const MEMBER: Rights = Rights {
        manage: false,
        own: true,
    };

    fn connector(name: &str) -> Connector {
        Connector {
            name: name.into(),
            description: format!("{name} things."),
            operations: Vec::new(),
            offered: true,
            usable: Access::Usable,
            connects: vec!["user".into()],
            keyed: false,
            fields: Vec::new(),
            oauth: true,
        }
    }

    fn account(name: &str) -> Connection {
        Connection {
            connector: name.into(),
            scope: "user".into(),
            account: "a1".into(),
            name: "a1".into(),
            identity: None,
            needs_reconnect: false,
            suspended: false,
            last4: None,
            created_at: String::new(),
        }
    }

    fn names(cards: &[Card]) -> Vec<&str> {
        cards.iter().map(|card| card.connector.name.as_str()).collect()
    }

    #[test]
    fn the_rows_are_the_common_tools_first_and_at_most_six() {
        let all: Vec<Connector> = [
            "notion",
            "zendesk",
            "linear",
            "google-calendar",
            "github",
            "asana",
            "gmail",
            "slack",
        ]
        .into_iter()
        .chain(["google-drive"])
        .map(connector)
        .collect();
        let cards = setup_cards(&all, &[], MEMBER);
        assert_eq!(
            names(&cards),
            ["github", "slack", "gmail", "google-drive", "linear", "google-calendar"]
        );
        // With few of the common ones, the rest follow by name.
        let few: Vec<Connector> = ["zendesk", "github", "asana"].into_iter().map(connector).collect();
        assert_eq!(names(&setup_cards(&few, &[], MEMBER)), ["github", "asana", "zendesk"]);
    }

    #[test]
    fn only_what_this_person_can_connect_in_the_browser_is_offered() {
        let mut key_only = connector("jira");
        key_only.oauth = false;
        key_only.keyed = true;
        let mut refused = connector("linear");
        refused.usable = Access::Unavailable;
        let mut unsure = connector("slack");
        unsure.usable = Access::Unknown;
        let mut preview = connector("gmail");
        preview.offered = false;
        let mut org_only = connector("datadog");
        org_only.connects = vec!["org".into()];
        let ready = connector("github");
        let all = [key_only, refused, unsure, preview, org_only, ready];
        assert_eq!(names(&setup_cards(&all, &[], MEMBER)), ["github"]);
        // Without the right to connect an account of their own, nothing is offered.
        let nobody = Rights {
            manage: false,
            own: false,
        };
        assert!(setup_cards(&all, &[], nobody).is_empty());
    }

    #[test]
    fn a_connected_row_stays_and_reads_connected() {
        let all = [connector("github"), connector("slack")];
        let held = [account("slack")];
        let cards = setup_cards(&all, &held, MEMBER);
        assert_eq!(names(&cards), ["github", "slack"]);
        let state = |card: &Card| row_status(card, MEMBER).map(|state| (state.label, state.tone));
        assert_eq!(state(&cards[1]), Some(("Connected".into(), Tone::On)));
        // A row to connect has no status: it draws Connect, the one `row_end` draws in Settings.
        assert_eq!(state(&cards[0]), None);
        assert!(quick_connect(&cards[0], MEMBER) && !quick_connect(&cards[1], MEMBER));
        // An account that needs reconnecting is not Connected, and the row says so.
        let mut stale = account("slack");
        stale.needs_reconnect = true;
        let cards = setup_cards(&all, &[stale], MEMBER);
        assert_eq!(
            state(&cards[1]).map(|(label, _)| label),
            Some("Reconnect needed".into())
        );
    }

    #[test]
    fn a_member_with_nothing_to_connect_is_told_why_in_one_line() {
        let mut refused = connector("github");
        refused.usable = Access::Unavailable;
        assert_eq!(empty_line(&[refused.clone(), connector("slack")]), NOT_TURNED_ON);
        // Not offered by this Gateway at all is no one's choice: the line only says nothing is ready.
        refused.offered = false;
        assert_eq!(empty_line(&[refused]), NOTHING_TO_OFFER);
        assert_eq!(empty_line(&[]), NOTHING_TO_OFFER);
    }

    #[test]
    fn an_organizations_account_is_not_the_persons_own() {
        let mut org = account("github");
        org.scope = "org".into();
        let cards = setup_cards(&[connector("github")], &[org], MEMBER);
        assert!(
            quick_connect(&cards[0], MEMBER),
            "the person still has nothing of their own"
        );
    }
}
