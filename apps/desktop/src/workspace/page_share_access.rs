//! Who can open a page, as the Share popover reads and writes it (`page_share.rs`), with no view. Each of a page's
//! shares has one audience (`org`, `public`, `teams`, `people` or `external`) and one role. General access is the one
//! `org` or `public` share. People with access are the teams, people and people outside of the other shares. A change
//! computes the shares that hold the new access, creates the new ones first, then revokes the ones they replace.

use nexus_desktop_core::sharing::Audience;
use serde_json::{Value, json};

use super::library_view::actions::dialog::share::{expiry_choices, link, strings, word};

/// Commenter stays off until Gateway serves the `comment` role. While it is off, the roles are Viewer and Editor.
pub(super) const COMMENTER: bool = false;

/// What a reader may do: open the page and read its threads, also post in them, or also edit the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    View,
    Comment,
    Edit,
}

impl Role {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Comment => "comment",
            Self::Edit => "edit",
        }
    }

    pub(super) fn from_key(key: &str) -> Self {
        match key {
            "edit" => Self::Edit,
            "comment" => Self::Comment,
            _ => Self::View,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::View => "Viewer",
            Self::Comment => "Commenter",
            Self::Edit => "Editor",
        }
    }
}

/// The roles `kind` may get. A public link only views, because a comment needs a signed-in reader. People outside
/// never edit.
pub(super) fn roles(kind: Audience) -> Vec<Role> {
    [Role::View, Role::Comment, Role::Edit]
        .into_iter()
        .filter(|role| COMMENTER || *role != Role::Comment)
        .filter(|role| match kind {
            Audience::Public => *role == Role::View,
            Audience::External => *role != Role::Edit,
            _ => true,
        })
        .collect()
}

/// The role of someone added: Commenter, or Viewer while Commenter is off.
pub(super) fn added_role() -> Role {
    if COMMENTER { Role::Comment } else { Role::View }
}

/// A team, a person in the organization or a person outside it, with their role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) kind: Audience,
    /// A team's slug, or a person's email.
    pub(super) id: String,
    pub(super) role: Role,
}

/// Who can open the page.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Access {
    /// The organization or anyone with the link, and their role.
    pub(super) general: Option<(Audience, Role)>,
    pub(super) members: Vec<Member>,
    /// The version readers see; none follows the latest. Editors always write the latest.
    pub(super) pin: Option<u64>,
}

/// How the public link expires: at the time it has now, after a duration such as `7d`, or never.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Expiry {
    At(String),
    In(String),
    Never,
}

impl Expiry {
    pub(super) fn selected(value: &str, public: Option<&Value>) -> Self {
        match value {
            "current" => public
                .and_then(|share| share["expiresAt"].as_str())
                .map_or(Self::Never, |at| Self::At(at.into())),
            "" => Self::Never,
            duration => Self::In(duration.into()),
        }
    }
}

/// Offer the existing public link's expiry first so changes to other shares leave its URL intact.
pub(super) fn public_expiry_choices(policy: &Value, public: Option<&Value>) -> Vec<(String, String)> {
    let mut choices = expiry_choices(policy);
    if let Some(share) = public {
        if let Some(at) = share["expiresAt"].as_str() {
            choices.insert(0, ("current".into(), format!("Until {}", at.get(..10).unwrap_or(at))));
        } else if policy["artifacts.external.expiry"]["required"] != true
            && !choices.iter().any(|(value, _)| value.is_empty())
        {
            choices.insert(0, ("current".into(), "Current link has no expiry".into()));
        }
    }
    choices
}

impl Access {
    /// Read a page's active shares, newest first. The newest `org` or `public` share is general access, and the
    /// newest reader's share says which version readers see.
    pub(super) fn read(shares: &[Value]) -> Self {
        let mut access = Access::default();
        let mut pin_read = false;
        for share in shares {
            let kind = Audience::from_key(word(&share["audience"], "kind"));
            let role = Role::from_key(word(share, "pageRole"));
            if role != Role::Edit && !pin_read {
                access.pin = share["pageVersion"].as_u64();
                pin_read = true;
            }
            match kind {
                Audience::Org | Audience::Public => {
                    access.general.get_or_insert((kind, role));
                }
                Audience::Teams | Audience::People | Audience::External => {
                    let key = if kind == Audience::Teams { "teams" } else { "people" };
                    for id in strings(&share["audience"][key]) {
                        if access.member(kind, &id).is_none() {
                            access.members.push(Member { kind, id, role });
                        }
                    }
                }
                Audience::Private => {}
            }
        }
        access
    }

    pub(super) fn member(&self, kind: Audience, id: &str) -> Option<&Member> {
        self.members
            .iter()
            .find(|member| member.kind == kind && member.id == id)
    }

    /// Give `id` the role `role`, or take its access away with none.
    pub(super) fn set_member(&mut self, kind: Audience, id: &str, role: Option<Role>) {
        let at = self
            .members
            .iter()
            .position(|member| member.kind == kind && member.id == id);
        match (at, role) {
            (Some(at), Some(role)) => self.members[at].role = role,
            (Some(at), None) => {
                self.members.remove(at);
            }
            (None, Some(role)) => self.members.push(Member {
                kind,
                id: id.to_string(),
                role,
            }),
            (None, None) => {}
        }
    }

    /// The shares that hold this access, as `POST /v1/pages/{id}/share` bodies: one for general access, then one per
    /// kind and role for the people with access.
    pub(super) fn bodies(&self, expiry: &Expiry) -> Vec<Value> {
        let mut bodies: Vec<Value> = self
            .general
            .iter()
            .map(|(kind, role)| self.body(*kind, *role, &[], expiry))
            .collect();
        for kind in [Audience::Teams, Audience::People, Audience::External] {
            for role in [Role::View, Role::Comment, Role::Edit] {
                let mut who: Vec<String> = self
                    .members
                    .iter()
                    .filter(|member| member.kind == kind && member.role == role)
                    .map(|member| member.id.clone())
                    .collect();
                if !who.is_empty() {
                    who.sort();
                    bodies.push(self.body(kind, role, &who, expiry));
                }
            }
        }
        bodies
    }

    fn body(&self, kind: Audience, role: Role, who: &[String], expiry: &Expiry) -> Value {
        let mut body = json!({"audience": kind.key(), "role": role.key()});
        match kind {
            Audience::Teams => body["teams"] = json!(who),
            Audience::People | Audience::External => body["people"] = json!(who),
            _ => {}
        }
        if let Some(pin) = self.pin.filter(|_| role != Role::Edit) {
            body["version"] = json!(pin);
        }
        if kind == Audience::Public {
            match expiry {
                Expiry::At(at) => body["expiresAt"] = json!(at),
                Expiry::In(duration) => body["expiresIn"] = json!(duration),
                Expiry::Never => {}
            }
        }
        body
    }
}

/// What a change sends: the bodies of the shares to create, then the ids of the shares to revoke. A share that already
/// holds one of `bodies` stays, so its link keeps working.
pub(super) fn plan(shares: &[Value], bodies: Vec<Value>) -> (Vec<Value>, Vec<String>) {
    let mut kept = vec![false; shares.len()];
    let mut create = Vec::new();
    for body in bodies {
        match (0..shares.len()).find(|&at| !kept[at] && holds(&shares[at], &body)) {
            Some(at) => kept[at] = true,
            None => create.push(body),
        }
    }
    let revoke = shares
        .iter()
        .zip(kept)
        .filter(|(_, kept)| !kept)
        .map(|(share, _)| word(share, "id").to_string())
        .collect();
    (create, revoke)
}

/// Whether `share` is what `body` would make. A new expiry (`expiresIn`) always makes a new share.
fn holds(share: &Value, body: &Value) -> bool {
    let audience = &share["audience"];
    let sorted = |value: &Value| {
        let mut list = strings(value);
        list.sort();
        list
    };
    body["audience"] == word(audience, "kind")
        && body["role"] == Role::from_key(word(share, "pageRole")).key()
        && sorted(&audience["teams"]) == sorted(&body["teams"])
        && sorted(&audience["people"]) == sorted(&body["people"])
        && share["pageVersion"].as_u64() == body["version"].as_u64()
        && body["expiresIn"].is_null()
        && share["expiresAt"].as_str() == body["expiresAt"].as_str()
}

/// The link Copy link copies: the general access share's, else the newest share's. None while only you can open the
/// page. `shares` are the active ones, newest first.
// The seam for the page's own link: once Gateway names one link for every reader (`/a/<page id>`), return it here.
pub(super) fn copy_link(shares: &[Value], site: &str) -> Option<String> {
    let general = shares
        .iter()
        .find(|share| matches!(word(&share["audience"], "kind"), "org" | "public"));
    general.or(shares.first()).and_then(|share| link(share, site))
}

/// General access in the popover's words, for organization `org`.
pub(super) fn general_label(general: Option<Audience>, org: &str) -> String {
    match general {
        Some(Audience::Org) => format!("Anyone at {org}"),
        Some(Audience::Public) => "Anyone with the link".into(),
        _ => "Only people with access".into(),
    }
}

/// Who can open the link Copy link copies, for the popover's foot.
pub(super) fn who_opens(access: &Access, org: &str) -> String {
    match access.general {
        Some((Audience::Org, _)) => format!("Anyone at {org} can open this link"),
        Some((Audience::Public, _)) => "Anyone with the link can open it".into(),
        _ if access.members.is_empty() => "Only you can open it".into(),
        _ => "Only people with access can open this link".into(),
    }
}

/// What a typed name adds: a member by email or name, a team by slug or name, else an email as a person outside.
/// `people` are (email, name) and `teams` (slug, name).
pub(super) fn resolve(
    typed: &str,
    people: &[(String, String)],
    teams: &[(String, String)],
) -> Option<(Audience, String)> {
    let typed = typed.trim();
    let same = |text: &str| text.eq_ignore_ascii_case(typed);
    if let Some((email, _)) = people.iter().find(|(email, name)| same(email) || same(name)) {
        return Some((Audience::People, email.clone()));
    }
    if let Some((slug, _)) = teams.iter().find(|(slug, name)| same(slug) || same(name)) {
        return Some((Audience::Teams, slug.clone()));
    }
    (typed.contains('@') && !typed.contains(char::is_whitespace)).then(|| (Audience::External, typed.to_lowercase()))
}

/// The members and teams whose name or id has `query`, less you and those with access already: up to five, as
/// (kind, id, name).
pub(super) fn suggestions(
    query: &str,
    people: &[(String, String)],
    teams: &[(String, String)],
    access: &Access,
    me: &str,
) -> Vec<(Audience, String, String)> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let people = people.iter().map(|(id, name)| (Audience::People, id, name));
    let teams = teams.iter().map(|(id, name)| (Audience::Teams, id, name));
    people
        .chain(teams)
        .filter(|(kind, id, name)| {
            (id.to_lowercase().contains(&query) || name.to_lowercase().contains(&query))
                && !id.eq_ignore_ascii_case(me)
                && access.member(*kind, id).is_none()
        })
        .take(5)
        .map(|(kind, id, name)| (kind, id.clone(), name.clone()))
        .collect()
}

/// The extension of a page's source: Markdown for a doc, text for a sheet, HTML for a site or a design.
pub(super) fn source_extension(format: Option<&str>) -> &'static str {
    match format {
        Some("md") => "md",
        Some("sheet") => "txt",
        _ => "html",
    }
}

/// A saved file's name: the title as Nexus UI names its downloads, with `extension`.
pub(super) fn file_name(title: &str, extension: &str) -> String {
    let name = super::chat_menu::markdown_filename(title);
    format!("{}.{extension}", name.strip_suffix(".md").unwrap_or(&name))
}

#[cfg(test)]
#[path = "page_share_access_tests.rs"]
mod tests;
