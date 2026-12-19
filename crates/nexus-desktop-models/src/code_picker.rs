//! The model picker's rules, independent of the window and its input events. One picker serves every
//! session, with or without a project: it lists models by source, and the source decides the agent that runs them.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<A> {
    pub agent: A,
    /// None selects the agent's own default model.
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section<A> {
    Favorites,
    Agent(A),
}

pub struct Model {
    pub id: String,
    pub name: String,
}

/// Where a model's calls go (P32's browse groups). A linked plan runs that vendor's own agent (Claude Code, Codex);
/// everything else runs the Nexus agent through Gateway. The organization's keys have no group yet: the desktop does
/// not read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Plans,
    Gateway,
}

impl Source {
    /// The group's label in the picker.
    pub fn heading(self) -> &'static str {
        match self {
            Source::Plans => "Your plans",
            Source::Gateway => "Gateway",
        }
    }

    /// A vendor's coding agent runs on that vendor's plan; Nexus's own agent runs on Gateway.
    pub fn of(agent: nexus_workbench::event::SessionAgent) -> Source {
        if agent.coding().is_some() {
            Source::Plans
        } else {
            Source::Gateway
        }
    }
}

pub struct Catalog<A> {
    pub agent: A,
    /// The group it lists under. Catalogs are listed by source, Your plans first (`order_by_source`).
    pub source: Source,
    pub name: String,
    pub installed: bool,
    /// The name of its Default row, the model the agent's default runs. None for a set that lists models only.
    pub default_name: Option<String>,
    /// The models after the agent's default and aliases of it have been folded into the default row.
    pub models: Vec<Model>,
}

/// The name of an agent's Default row and of the chip when no model is picked: the model the default runs, without a
/// suffix ("Opus 5.5"). The detail pane says the agent's configuration picks it. "Agent model" when the model is unknown.
pub fn default_label(runs: Option<&str>) -> String {
    match runs {
        Some(model) => model.into(),
        None => "Agent model".into(),
    }
}

/// The Default row's name when a listed model has the same one. An agent that reports no default entry (Codex) names
/// its Default row after its first model, so two rows read "GPT-6.3-Astra": the agent's own pick and that model.
/// "GPT-6.3-Astra · Default" tells them apart.
pub fn distinguish_default(name: String, models: &[Model]) -> String {
    if models.iter().any(|model| model.name == name) {
        format!("{name} \u{b7} Default")
    } else {
        name
    }
}

/// Claude Code's own "Default (recommended)" entry: the picker's "Default" row already stands for it.
pub fn is_default_entry(model: &nexus_workbench::agent_models::Model) -> bool {
    model.id == "default"
}

/// The model id of the Auto row: Gateway's router picks the model when the session starts, the person's plan first.
pub const AUTO: &str = "auto";

/// An agent's rows with Auto first, when `offered`: a new session of an agent that `takes_auto` (the agents crate). An open session
/// keeps its model, so it never offers Auto.
pub fn with_auto(offered: bool, models: Vec<Model>) -> Vec<Model> {
    if !offered {
        return models;
    }
    std::iter::once(Model {
        id: AUTO.into(),
        name: "Auto".into(),
    })
    .chain(models.into_iter().filter(|model| model.id != AUTO))
    .collect()
}

/// An existing local session stays local even when the new-session form remembers a server.
pub fn target_machine(
    in_session: bool,
    session_machine: Option<String>,
    new_project_machine: Option<&str>,
) -> Option<String> {
    if in_session {
        session_machine
    } else {
        new_project_machine.map(str::to_owned)
    }
}

/// Clicks, keyboard picks and favorite shortcuts use the same current catalog and readiness check.
pub fn can_pick<A: Copy + Eq>(catalogs: &[Catalog<A>], ready: bool, session_agent: Option<A>, row: &Row<A>) -> bool {
    ready
        && session_agent.is_none_or(|agent| agent == row.agent)
        && catalogs.iter().any(|catalog| {
            catalog.agent == row.agent
                && catalog.installed
                && row
                    .model
                    .as_ref()
                    .is_none_or(|id| catalog.models.iter().any(|model| model.id == *id))
        })
}

/// Search spans installed agents for a new session, but never changes an existing session's agent.
pub fn rows<A: Copy + Eq>(
    catalogs: &[Catalog<A>],
    ready: bool,
    session_agent: Option<A>,
    section: Section<A>,
    favorites: &[Row<A>],
    query: &str,
) -> Vec<Row<A>> {
    grouped_rows(catalogs, ready, session_agent, section, favorites, query)
        .into_iter()
        .map(|(_, row)| row)
        .collect()
}

/// The rows [`rows`] lists, each with the group it lists under: its catalog's source, or none for a favorite, which
/// lists under Pinned.
fn grouped_rows<A: Copy + Eq>(
    catalogs: &[Catalog<A>],
    ready: bool,
    session_agent: Option<A>,
    section: Section<A>,
    favorites: &[Row<A>],
    query: &str,
) -> Vec<(Option<Source>, Row<A>)> {
    if !ready {
        return Vec::new();
    }
    let query = query.trim().to_lowercase();
    if session_agent.is_none() && query.is_empty() && matches!(section, Section::Favorites) {
        let mut rows: Vec<(Option<Source>, Row<A>)> = Vec::new();
        for row in favorites {
            if can_pick(catalogs, ready, session_agent, row) && !rows.iter().any(|(_, listed)| listed == row) {
                rows.push((None, row.clone()));
            }
        }
        return rows;
    }
    catalogs
        .iter()
        .filter(|catalog| {
            catalog.installed
                && match session_agent {
                    Some(agent) => catalog.agent == agent,
                    None if query.is_empty() => section == Section::Agent(catalog.agent),
                    None => true,
                }
        })
        .flat_map(|catalog| {
            let source = catalog.source;
            catalog_rows(catalog, &query)
                .into_iter()
                .map(move |row| (Some(source), row))
        })
        .collect()
}

/// The rows one catalog lists for `query`: its Default row when it has one, then its models.
fn catalog_rows<A: Copy + Eq>(catalog: &Catalog<A>, query: &str) -> Vec<Row<A>> {
    catalog
        .default_name
        .as_deref()
        .map(|name| (None, name))
        .into_iter()
        .chain(
            catalog
                .models
                .iter()
                .map(|model| (Some(model.id.as_str()), model.name.as_str())),
        )
        .filter(|(id, name)| {
            query.is_empty()
                || [*name, id.unwrap_or_default(), catalog.name.as_str()]
                    .iter()
                    .any(|field| field.to_lowercase().contains(query))
                // The Default row's name no longer says "Default", so searching that word still finds it.
                || (id.is_none() && "default".contains(query))
        })
        .map(|(model, _)| Row {
            agent: catalog.agent,
            model: model.map(str::to_owned),
        })
        .collect()
}

/// The group a listed row belongs to: the source of the catalog that lists it. A Default row belongs to the catalog
/// that has one, as OpenCode's Gateway set lists models only.
pub fn source_of<A: Copy + Eq>(catalogs: &[Catalog<A>], row: &Row<A>) -> Option<Source> {
    catalogs
        .iter()
        .find(|catalog| {
            catalog.agent == row.agent
                && match &row.model {
                    None => catalog.default_name.is_some(),
                    Some(id) => catalog.models.iter().any(|model| &model.id == id),
                }
        })
        .map(|catalog| catalog.source)
}

/// The model panel's list (P32): calm by default, so only the pinned models show, followed by "More models". Browsing
/// adds every installed agent's rows, Your plans first, without the favorites, so a favorite shows once. With no
/// favorite there is nothing to be calm about, so the panel browses at once. A search or an open session lists as
/// `rows` does.
pub struct Panel<A> {
    pub rows: Vec<Row<A>>,
    /// Each group's heading, in list order: its source and the index of the first row under it. Favorites list first,
    /// under Pinned, and have none.
    pub groups: Vec<(Source, usize)>,
    /// How many of `rows` are favorites, at the top.
    pub starred: usize,
    /// Only the pinned models are listed: the panel draws "More models" under them.
    pub calm: bool,
}

pub fn panel_rows<A: Copy + Eq>(
    catalogs: &[Catalog<A>],
    ready: bool,
    session_agent: Option<A>,
    favorites: &[Row<A>],
    query: &str,
    browse: bool,
) -> Panel<A> {
    if session_agent.is_some() || !query.trim().is_empty() {
        let mut rows = Vec::new();
        let mut groups: Vec<(Source, usize)> = Vec::new();
        for (source, row) in grouped_rows(catalogs, ready, session_agent, Section::Favorites, favorites, query) {
            if let Some(source) = source
                && groups.last().map(|(group, _)| *group) != Some(source)
            {
                groups.push((source, rows.len()));
            }
            rows.push(row);
        }
        return Panel {
            rows,
            groups,
            starred: 0,
            calm: false,
        };
    }
    let mut listed = listed_favorites(catalogs, ready, favorites);
    let starred = listed.len();
    if !browse && starred > 0 {
        return Panel {
            rows: listed,
            groups: Vec::new(),
            starred,
            calm: true,
        };
    }
    let mut groups = Vec::new();
    let mut group = None;
    if ready {
        for catalog in catalogs.iter().filter(|catalog| catalog.installed) {
            for row in catalog_rows(catalog, "") {
                if listed[..starred].contains(&row) {
                    continue;
                }
                if group != Some(catalog.source) {
                    groups.push((catalog.source, listed.len()));
                    group = Some(catalog.source);
                }
                listed.push(row);
            }
        }
    }
    Panel {
        rows: listed,
        groups,
        starred,
        calm: false,
    }
}

/// A heading over the panel's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    /// The heading over "Auto · any agent".
    Auto,
    /// The heading over the pinned models, and over an empty Pinned.
    Pinned,
    /// A group's heading: where its models' calls go.
    Source(Source),
}

/// One item of the panel's list, in the order it draws. Headings and the rows around the models are items too, so the
/// list counts its items without building them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelItem {
    /// "No model matches." and its kin.
    Empty,
    Heading(Heading),
    /// "Pin a model to keep it here, with a digit to pick it."
    PinnedNote,
    /// "Auto · any agent".
    AutoAgent,
    /// A model row, by its place in [`Panel::rows`].
    Model(usize),
    /// "More models", the calm panel's foot.
    MoreModels,
    /// The gap before the agents that can't run here.
    Gap,
    /// A row under the models, by its place in the panel's missing rows.
    Missing(usize),
    /// The way to Settings › Agents and plans.
    MissingSettings,
    /// A blocked model, by its place in the panel's blocked rows.
    Blocked(usize),
}

/// What the panel draws around its rows, as the window reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanelExtras {
    /// Nothing is listed, so the panel says so.
    pub empty: bool,
    /// "Auto · any agent" is offered above the rows.
    pub auto_any: bool,
    /// The note under an empty Pinned.
    pub pinned_note: bool,
    /// How many agents that can't run here follow the rows.
    pub missing: usize,
    /// The way to Settings › Agents and plans follows them.
    pub missing_settings: bool,
    /// How many blocked models follow the rows.
    pub blocked: usize,
}

/// The panel's list: its items in drawing order, and the item that shows each place the cursor can be.
pub struct PanelList {
    pub items: Vec<PanelItem>,
    /// For each cursor place, its item: the model rows in order, then "More models" or the rows under the models.
    cursor_items: Vec<usize>,
}

impl PanelList {
    /// How many items the list draws.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list draws nothing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The item at `ix`.
    pub fn item(&self, ix: usize) -> Option<PanelItem> {
        self.items.get(ix).copied()
    }

    /// The item that shows the row at `cursor`, for the list to scroll to.
    pub fn item_of_cursor(&self, cursor: usize) -> Option<usize> {
        self.cursor_items.get(cursor).copied()
    }
}

/// The panel's items, from its rows and what the window draws around them.
pub fn panel_list<A>(panel: &Panel<A>, extras: PanelExtras) -> PanelList {
    let rows = panel.rows.len();
    let mut items = Vec::with_capacity(rows + extras.missing + extras.blocked + 8);
    let mut cursor_items = Vec::with_capacity(rows + extras.missing + usize::from(panel.calm));
    if extras.empty {
        items.push(PanelItem::Empty);
    }
    if extras.auto_any {
        items.push(PanelItem::Heading(Heading::Auto));
        items.push(PanelItem::AutoAgent);
    }
    if extras.pinned_note {
        items.push(PanelItem::Heading(Heading::Pinned));
        items.push(PanelItem::PinnedNote);
    }
    let mut groups = panel.groups.iter().peekable();
    for ix in 0..rows {
        if ix < panel.starred && ix == 0 {
            items.push(PanelItem::Heading(Heading::Pinned));
        } else if groups.peek().is_some_and(|(_, at)| *at == ix)
            && let Some((source, _)) = groups.next()
        {
            items.push(PanelItem::Heading(Heading::Source(*source)));
        }
        cursor_items.push(items.len());
        items.push(PanelItem::Model(ix));
    }
    if panel.calm {
        cursor_items.push(items.len());
        items.push(PanelItem::MoreModels);
    }
    if extras.missing > 0 {
        items.push(PanelItem::Gap);
        for ix in 0..extras.missing {
            cursor_items.push(items.len());
            items.push(PanelItem::Missing(ix));
        }
        if extras.missing_settings {
            items.push(PanelItem::MissingSettings);
        }
    }
    for ix in 0..extras.blocked {
        items.push(PanelItem::Blocked(ix));
    }
    PanelList { items, cursor_items }
}

/// Lists the catalogs by source, Your plans first, keeping each source's own order.
pub fn order_by_source<A>(catalogs: &mut [Catalog<A>]) {
    catalogs.sort_by_key(|catalog| catalog.source);
}

/// The favorites the panel lists, in order: once each, only those that can be picked now. Their places are the
/// Ctrl+1 to Ctrl+9 shortcuts, for the badges and the keys alike.
pub fn listed_favorites<A: Copy + Eq>(catalogs: &[Catalog<A>], ready: bool, favorites: &[Row<A>]) -> Vec<Row<A>> {
    rows(catalogs, ready, None, Section::Favorites, favorites, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Agent {
        Claude,
        Codex,
        Missing,
    }
    use Agent::*;

    fn row(agent: Agent, model: Option<&str>) -> Row<Agent> {
        Row {
            agent,
            model: model.map(str::to_owned),
        }
    }

    fn catalogs() -> Vec<Catalog<Agent>> {
        [
            (Claude, "Claude Code", "Opus", "sonnet", "Sonnet"),
            (Codex, "Codex", "GPT", "codex-mini", "Mini"),
            (Missing, "Missing", "Missing default", "missing-model", "Missing model"),
        ]
        .into_iter()
        .map(|(agent, name, default_name, id, model_name)| Catalog {
            agent,
            source: Source::Plans,
            name: name.into(),
            installed: agent != Missing,
            default_name: Some(default_name.into()),
            models: vec![Model {
                id: id.into(),
                name: model_name.into(),
            }],
        })
        .collect()
    }

    #[test]
    fn a_default_row_named_like_a_listed_model_says_it_is_the_default() {
        let models = vec![Model {
            id: "gpt-6.3-astra".into(),
            name: "GPT-6.3-Astra".into(),
        }];
        assert_eq!(
            distinguish_default("GPT-6.3-Astra".into(), &models),
            "GPT-6.3-Astra \u{b7} Default"
        );
        assert_eq!(distinguish_default("Opus 5.5".into(), &models), "Opus 5.5");
    }

    #[test]
    fn a_session_uses_its_own_machine_instead_of_the_new_session_project() {
        assert_eq!(target_machine(true, None, Some("unrelated-server")), None);
        assert_eq!(
            target_machine(true, Some("session-server".into()), Some("unrelated-server")),
            Some("session-server".into())
        );
        assert_eq!(
            target_machine(false, None, Some("project-server")),
            Some("project-server".into())
        );
        assert_eq!(target_machine(false, None, None), None);
    }

    #[test]
    fn a_new_session_lists_auto_first_and_an_open_session_never_does() {
        let models = || {
            vec![Model {
                id: "sonnet".into(),
                name: "Sonnet".into(),
            }]
        };
        let offered: Vec<String> = with_auto(true, models()).into_iter().map(|model| model.id).collect();
        assert_eq!(offered, [AUTO, "sonnet"]);
        let kept: Vec<String> = with_auto(false, models()).into_iter().map(|model| model.id).collect();
        assert_eq!(kept, ["sonnet"]);
        let mut catalog = catalogs();
        catalog[0].models = with_auto(true, std::mem::take(&mut catalog[0].models));
        assert!(can_pick(&catalog, true, None, &row(Claude, Some(AUTO))));
        assert_eq!(
            rows(&catalog, true, None, Section::Agent(Claude), &[], ""),
            [row(Claude, None), row(Claude, Some(AUTO)), row(Claude, Some("sonnet"))]
        );
        assert_eq!(
            rows(&catalog, true, None, Section::Favorites, &[], "auto"),
            [row(Claude, Some(AUTO))]
        );
    }

    #[test]
    fn the_default_row_names_the_model_without_a_suffix() {
        assert_eq!(default_label(Some("Opus 5.5")), "Opus 5.5");
        assert_eq!(default_label(Some("GPT-6.2-Sol")), "GPT-6.2-Sol");
        assert_eq!(default_label(None), "Agent model");
    }

    #[test]
    fn searching_default_finds_the_default_row() {
        let mut catalog = catalogs();
        catalog[0].default_name = Some(default_label(Some("Opus")));
        assert_eq!(
            rows(&catalog, true, Some(Claude), Section::Favorites, &[], "default"),
            [row(Claude, None)]
        );
    }

    #[test]
    fn browsing_lists_one_agent_with_a_single_default() {
        assert_eq!(
            rows(&catalogs(), true, None, Section::Agent(Claude), &[], ""),
            [row(Claude, None), row(Claude, Some("sonnet"))]
        );
        assert!(rows(&catalogs(), true, None, Section::Agent(Missing), &[], "").is_empty());
    }

    #[test]
    fn searching_matches_name_id_and_agent_across_installed_agents() {
        let catalog = catalogs();
        for (query, expected) in [
            ("  sOnNeT  ", vec![row(Claude, Some("sonnet"))]),
            ("codex-mini", vec![row(Codex, Some("codex-mini"))]),
            ("CODEX", vec![row(Codex, None), row(Codex, Some("codex-mini"))]),
            ("Opus", vec![row(Claude, None)]),
            ("missing", vec![]),
            ("no results", vec![]),
        ] {
            assert_eq!(
                rows(&catalog, true, None, Section::Favorites, &[], query),
                expected,
                "{query}"
            );
        }
    }

    #[test]
    fn clearing_search_returns_to_the_remembered_section() {
        let catalog = catalogs();
        let favorites = [row(Codex, Some("codex-mini"))];
        for query in ["", "   "] {
            assert_eq!(
                rows(&catalog, true, None, Section::Favorites, &favorites, query),
                favorites
            );
            assert_eq!(
                rows(&catalog, true, None, Section::Agent(Claude), &favorites, query),
                [row(Claude, None), row(Claude, Some("sonnet"))]
            );
        }
    }

    #[test]
    fn existing_session_never_lists_or_accepts_another_agent() {
        let catalog = catalogs();
        for section in [Section::Favorites, Section::Agent(Codex)] {
            assert_eq!(
                rows(&catalog, true, Some(Claude), section, &[], ""),
                [row(Claude, None), row(Claude, Some("sonnet"))]
            );
            assert!(rows(&catalog, true, Some(Claude), section, &[], "codex").is_empty());
            assert_eq!(
                rows(&catalog, true, Some(Claude), section, &[], "sonnet"),
                [row(Claude, Some("sonnet"))]
            );
        }
        assert!(!can_pick(&catalog, true, Some(Claude), &row(Codex, None)));
    }

    #[test]
    fn favorites_keep_order_but_drop_duplicates_missing_agents_and_removed_models() {
        let favorites = [
            row(Codex, Some("codex-mini")),
            row(Missing, None),
            row(Claude, Some("removed")),
            row(Codex, Some("codex-mini")),
            row(Claude, None),
        ];
        assert_eq!(
            rows(&catalogs(), true, None, Section::Favorites, &favorites, ""),
            [row(Codex, Some("codex-mini")), row(Claude, None)]
        );
        assert!(rows(&catalogs(), true, None, Section::Favorites, &[], "").is_empty());
    }

    #[test]
    fn shortcut_places_count_the_listed_favorites_not_the_stored_ones() {
        // Stored: a removed model before a kept one. The panel lists only the kept one, first, so it is Ctrl+1.
        let favorites = [row(Claude, Some("removed")), row(Codex, None)];
        let listed = listed_favorites(&catalogs(), true, &favorites);
        assert_eq!(listed, [row(Codex, None)]);
        let panel = panel_rows(&catalogs(), true, None, &favorites, "", true);
        assert_eq!(panel.rows[..panel.starred], listed[..]);
    }

    #[test]
    fn loading_or_error_hides_rows_and_blocks_every_selection_path() {
        let catalog = catalogs();
        let favorites = [row(Claude, None)];
        for session in [None, Some(Claude)] {
            for section in [Section::Favorites, Section::Agent(Claude)] {
                for query in ["", "sonnet"] {
                    assert!(rows(&catalog, false, session, section, &favorites, query).is_empty());
                }
            }
            assert!(!can_pick(&catalog, false, session, &row(Claude, None)));
        }
        assert!(!can_pick(&catalog, true, None, &row(Missing, None)));
        assert!(!can_pick(&catalog, true, None, &row(Claude, Some("removed"))));
        assert!(can_pick(&catalog, true, None, &row(Claude, None)));
        assert!(can_pick(&catalog, true, None, &row(Claude, Some("sonnet"))));
    }

    #[test]
    fn a_catalog_refresh_invalidates_stale_rows_and_recovers_with_new_data() {
        let mut catalog = catalogs();
        let favorite = row(Claude, Some("sonnet"));
        assert!(can_pick(&catalog, true, None, &favorite));
        catalog[0].models.clear();
        assert!(!can_pick(&catalog, true, None, &favorite));
        assert!(rows(&catalog, true, None, Section::Favorites, &[favorite], "").is_empty());
        catalog[0].models.push(Model {
            id: "new-model".into(),
            name: "New model".into(),
        });
        assert_eq!(
            rows(&catalog, true, Some(Claude), Section::Agent(Claude), &[], "new"),
            [row(Claude, Some("new-model"))]
        );
    }

    #[test]
    fn the_panel_lists_favorites_once_then_every_installed_agent() {
        let favorites = [row(Codex, Some("codex-mini")), row(Missing, None)];
        let panel = panel_rows(&catalogs(), true, None, &favorites, "", true);
        assert_eq!(panel.starred, 1);
        assert_eq!(
            panel.rows,
            [
                row(Codex, Some("codex-mini")),
                row(Claude, None),
                row(Claude, Some("sonnet")),
                row(Codex, None),
            ]
        );
        // A search and an open session list as before, with no favorites on top.
        let found = panel_rows(&catalogs(), true, None, &favorites, "sonnet", false);
        assert_eq!((found.rows, found.starred), (vec![row(Claude, Some("sonnet"))], 0));
        assert_eq!(
            panel_rows(&catalogs(), true, Some(Claude), &favorites, "", false).rows,
            [row(Claude, None), row(Claude, Some("sonnet"))]
        );
        assert!(
            panel_rows(&catalogs(), false, None, &favorites, "", true)
                .rows
                .is_empty()
        );
    }

    #[test]
    fn the_panel_is_calm_until_all_models_and_browses_with_no_favorite() {
        let favorites = [row(Codex, Some("codex-mini"))];
        let calm = panel_rows(&catalogs(), true, None, &favorites, "", false);
        assert!(calm.calm);
        assert_eq!(calm.rows, favorites);
        // Nothing starred: the panel browses at once.
        let browsing = panel_rows(&catalogs(), true, None, &[], "", false);
        assert!(!browsing.calm);
        assert_eq!(browsing.rows.len(), 4);
        // Typing searches every model, calm or not.
        let found = panel_rows(&catalogs(), true, None, &favorites, "sonnet", false);
        assert!(!found.calm);
        assert_eq!(found.rows, [row(Claude, Some("sonnet"))]);
    }

    #[test]
    fn plans_list_before_gateway_whatever_the_agents_order() {
        let mut catalog = catalogs();
        catalog[0].source = Source::Gateway;
        order_by_source(&mut catalog);
        let agents: Vec<_> = catalog.iter().map(|catalog| catalog.agent).collect();
        assert_eq!(agents, [Codex, Missing, Claude]);
    }

    #[test]
    fn a_vendor_agent_runs_on_its_plan_and_nexus_on_gateway() {
        use nexus_workbench::event::SessionAgent;
        assert_eq!(Source::of(SessionAgent::Claude), Source::Plans);
        assert_eq!(Source::of(SessionAgent::Codex), Source::Plans);
        assert_eq!(Source::of(SessionAgent::Nexus), Source::Gateway);
    }

    /// One agent under two groups, as OpenCode lists its own providers and Gateway: the second set has no Default row.
    fn split_catalogs() -> Vec<Catalog<Agent>> {
        vec![
            Catalog {
                agent: Claude,
                source: Source::Plans,
                name: "Claude Code".into(),
                installed: true,
                default_name: Some("Opus \u{b7} Default".into()),
                models: vec![Model {
                    id: "sonnet".into(),
                    name: "Sonnet".into(),
                }],
            },
            Catalog {
                agent: Claude,
                source: Source::Gateway,
                name: "Claude Code".into(),
                installed: true,
                default_name: None,
                models: vec![Model {
                    id: "deepseek/deepseek-v4.1-flash".into(),
                    name: "DeepSeek V4.1 Flash".into(),
                }],
            },
        ]
    }

    #[test]
    fn one_agent_lists_both_of_its_sets_under_their_own_groups() {
        let catalogs = split_catalogs();
        let deepseek = row(Claude, Some("deepseek/deepseek-v4.1-flash"));
        let browsed = panel_rows(&catalogs, true, None, &[], "", true);
        assert!(!browsed.calm);
        assert_eq!(
            browsed.rows,
            [row(Claude, None), row(Claude, Some("sonnet")), deepseek.clone()]
        );
        assert_eq!(browsed.groups, [(Source::Plans, 0), (Source::Gateway, 2)]);
        // A search finds both sets, each under its group, and the Gateway set lists no Default row.
        let found = panel_rows(&catalogs, true, None, &[], "deepseek", false);
        assert_eq!(found.rows, std::slice::from_ref(&deepseek));
        assert_eq!(found.groups, [(Source::Gateway, 0)]);
        assert_eq!(
            rows(&catalogs, true, Some(Claude), Section::Agent(Claude), &[], ""),
            [row(Claude, None), row(Claude, Some("sonnet")), deepseek.clone()]
        );
        assert_eq!(source_of(&catalogs, &row(Claude, None)), Some(Source::Plans));
        assert_eq!(source_of(&catalogs, &row(Claude, Some("sonnet"))), Some(Source::Plans));
        assert_eq!(source_of(&catalogs, &deepseek), Some(Source::Gateway));
        assert_eq!(source_of(&catalogs, &row(Missing, None)), None);
    }

    #[test]
    fn the_list_puts_a_heading_over_each_group_and_keeps_headings_off_the_cursor() {
        let catalogs = split_catalogs();
        let panel = panel_rows(&catalogs, true, None, &[], "", true);
        let list = panel_list(&panel, PanelExtras::default());
        assert_eq!(
            list.items,
            [
                PanelItem::Heading(Heading::Source(Source::Plans)),
                PanelItem::Model(0),
                PanelItem::Model(1),
                PanelItem::Heading(Heading::Source(Source::Gateway)),
                PanelItem::Model(2),
            ]
        );
        // The cursor walks the rows only: each place maps past the headings.
        let items: Vec<_> = (0..4).map(|cursor| list.item_of_cursor(cursor)).collect();
        assert_eq!(items, [Some(1), Some(2), Some(4), None]);
    }

    #[test]
    fn the_list_counts_the_rows_around_the_models_in_the_cursors_order() {
        let favorites = [row(Codex, Some("codex-mini"))];
        let calm = panel_rows(&catalogs(), true, None, &favorites, "", false);
        let extras = PanelExtras {
            auto_any: true,
            ..PanelExtras::default()
        };
        let list = panel_list(&calm, extras);
        assert_eq!(
            list.items,
            [
                PanelItem::Heading(Heading::Auto),
                PanelItem::AutoAgent,
                PanelItem::Heading(Heading::Pinned),
                PanelItem::Model(0),
                PanelItem::MoreModels,
            ]
        );
        // "More models" is the cursor place after the rows.
        assert_eq!(list.item_of_cursor(0), Some(3));
        assert_eq!(list.item_of_cursor(1), Some(4));

        // An empty Pinned says how to fill it, and the agents that can't run here follow the rows.
        let browsing = panel_rows(&catalogs(), true, None, &[], "", true);
        let extras = PanelExtras {
            pinned_note: true,
            missing: 2,
            missing_settings: true,
            blocked: 1,
            ..PanelExtras::default()
        };
        let list = panel_list(&browsing, extras);
        assert_eq!(
            &list.items[..3],
            [
                PanelItem::Heading(Heading::Pinned),
                PanelItem::PinnedNote,
                PanelItem::Heading(Heading::Source(Source::Plans)),
            ]
        );
        assert_eq!(
            &list.items[7..],
            [
                PanelItem::Gap,
                PanelItem::Missing(0),
                PanelItem::Missing(1),
                PanelItem::MissingSettings,
                PanelItem::Blocked(0),
            ]
        );
        // The rows come first, then the rows under them: the cursor places match the keyboard's count.
        assert_eq!(list.item_of_cursor(0), Some(3));
        assert_eq!(list.item_of_cursor(3), Some(6));
        assert_eq!(list.item_of_cursor(4), Some(8));
        assert_eq!(list.item_of_cursor(5), Some(9));
        assert_eq!(list.item_of_cursor(6), None);
    }

    #[test]
    fn nothing_listed_is_one_item_with_no_cursor_places() {
        let panel = panel_rows(&catalogs(), true, None, &[], "no results", false);
        let list = panel_list(
            &panel,
            PanelExtras {
                empty: true,
                ..PanelExtras::default()
            },
        );
        assert_eq!(list.items, [PanelItem::Empty]);
        assert_eq!(list.item_of_cursor(0), None);
    }
}
