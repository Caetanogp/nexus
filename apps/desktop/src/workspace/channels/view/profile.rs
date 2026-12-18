use super::super::conversations::Profile;
use super::*;
use crate::pages::members_presence::{Status, Team};
use nexus_desktop_core::presence::Member;

fn visible_member(team: &Team, id: &str) -> Option<(Member, Status)> {
    if !team.shown() {
        return None;
    }
    let own = team.own.as_ref().is_some_and(|m| m.user_id == id);
    let person = if own {
        team.own.as_ref()?
    } else {
        team.members.iter().find(|m| m.user_id == id)?
    };
    Some((person.clone(), team.live(id, own)?.status))
}

impl Channels {
    pub(super) fn profile_trigger(&self, el: Stateful<Div>, m: &Message, cx: &Context<Self>) -> Stateful<Div> {
        let profile = Profile {
            actor: m.by.actor.clone(),
            name: self.author_name(m).to_owned(),
            handle: m.author.as_ref().map(|a| a.handle.clone()),
            avatar: m.author.as_ref().and_then(|a| a.avatar.clone()),
        };
        el.cursor_pointer()
            .tab_index(0)
            .aria_label(format!("View profile for {}", self.author_name(m)))
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                if this.writing.is_none() {
                    this.change_panel(Some(Mode::Profile), w, cx);
                    this.conversations.profile = Some(profile.clone());
                }
            }))
    }

    pub(super) fn member_profile(&self, m: &Profile, p: Palette, cx: &Context<Self>) -> Div {
        let name = m.name.as_str();
        let actor = &m.actor;
        let id = actor.strip_prefix("nexus:user:");
        let session = self.session.as_ref();
        let live = id.and_then(|id| {
            let host = self.host.as_ref()?.upgrade()?;
            visible_member(&host.read(cx).team_live(cx), id)
        });
        let email = live
            .as_ref()
            .and_then(|(member, _)| member.email.as_ref())
            .filter(|s| !s.trim().is_empty());
        let member = id
            .filter(|id| session.is_some_and(|s| s.actor != *actor && (live.is_some() || s.people.contains_key(*id))));
        let photo = m.avatar.as_deref().filter(|url| {
            [
                "https://avatars.slack-edge.com/",
                "https://secure.gravatar.com/",
                "https://lh3.googleusercontent.com/",
                "https://avatars.githubusercontent.com/",
            ]
            .iter()
            .any(|prefix| url.starts_with(prefix))
        });
        let portrait = avatar(name, actor, false, 144., p)
            .relative()
            .rounded(px(12.))
            .overflow_hidden()
            .when_some(photo, |el, url| {
                el.child(
                    img(SharedString::from(url.to_owned()))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            });
        let mut content = v_flex()
            .id("member-profile")
            .size_full()
            .overflow_y_scroll()
            .p(px(20.))
            .gap(px(12.))
            .child(h_flex().justify_center().flex_none().child(portrait))
            .child(
                title(name.to_owned(), p)
                    .text_size(px(21.))
                    .line_height(px(28.))
                    .flex_none(),
            );
        if let Some((_, state)) = &live {
            let (color, status) = match state {
                Status::Active | Status::Idle => (Palette::online(), "Online"),
                Status::Offline => (p.muted, "Offline"),
                Status::Hidden => (p.muted, "Hidden from teammates"),
            };
            content = content.child(
                h_flex()
                    .gap(px(8.))
                    .flex_none()
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(label(status, p)),
            );
        }
        if let Some(handle) = m.handle.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            content = content.child(label(format!("@{}", handle.trim_start_matches('@')), p));
        }
        if let Some(id) = member.filter(|_| self.directory.rooms.is_some()) {
            let target = id.to_owned();
            content = content
                .child(
                    action(
                        "message-member",
                        if self.conversations.running.is_some() {
                            "Opening…"
                        } else {
                            "Message"
                        },
                        p,
                    )
                    .border_1()
                    .border_color(p.control_ring(false))
                    .text_center()
                    .flex_none()
                    .on_click(cx.listener(move |this, _, w, cx| this.message_member(target.clone(), w, cx))),
                )
                .when_some(self.conversations.error.clone(), |el, e| {
                    el.child(label(e, p).text_color(p.destructive))
                });
        }
        let section = |name: &'static str| {
            title(name, p)
                .border_t_1()
                .border_color(p.control_ring(false))
                .pt(px(14.))
                .flex_none()
        };
        if let Some(email) = email {
            let address = email.clone();
            content = content
                .child(section("Contact information"))
                .child(label("Email address", p))
                .child(
                    action("copy-email", email.clone(), p)
                        .truncate()
                        .aria_label("Copy email address")
                        .tooltip(|w, cx| Tooltip::new("Copy email address").build(w, cx))
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(address.clone()))),
                );
        }
        if let (Some(id), Some(rooms)) = (member, &self.directory.rooms) {
            let mut first = true;
            for room in rooms.values().filter(|r| r.members.iter().any(|user| user == id)) {
                if first {
                    content = content.child(section("Shared direct messages"));
                    first = false;
                }
                let path = room.path.clone();
                content = content.child(
                    action(format!("profile-{path}"), self.path_label(&path), p)
                        .truncate()
                        .flex_none()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.navigate(
                                Destination {
                                    path: Some(path.clone()),
                                    root: None,
                                },
                                w,
                                cx,
                            )
                        })),
                );
            }
        }
        div().size_full().min_w_0().child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::{Member, Status, Team, visible_member};

    #[test]
    fn presence_requires_a_matching_visible_record() {
        let person = Member {
            user_id: "u".into(),
            name: None,
            email: None,
            online: true,
            activity: None,
        };
        let mut team = Team {
            members: vec![person.clone()],
            ..Team::default()
        };
        assert!(visible_member(&team, "u").is_none());
        team.loaded = true;
        assert!(visible_member(&team, "other").is_none());
        assert!(matches!(visible_member(&team, "u"), Some((_, Status::Idle))));
        team.members[0].online = false;
        assert!(matches!(visible_member(&team, "u"), Some((_, Status::Offline))));
        team.members.clear();
        team.own = Some(person);
        team.show_online = Some(false);
        assert!(matches!(visible_member(&team, "u"), Some((_, Status::Hidden))));
        team.unavailable = true;
        assert!(visible_member(&team, "u").is_none());
    }
}
