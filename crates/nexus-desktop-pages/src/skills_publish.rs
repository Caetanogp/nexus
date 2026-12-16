//! Publish a personal skill as a one-skill setup in the catalog, and mark the skills already published.
//! A setup published from the desktop app takes the skill's name as its slug (`publish_body`), so a published
//! setup whose slug is a skill's name marks that skill.
use std::collections::BTreeMap;

use gpui_kit::*;
use serde_json::Value;

use super::SkillsPage;
use super::model::Skill;
use crate::import_setup::{Imported, Published, publish_body, publish_problem, published_link};
use crate::{Verb, fetch};

#[derive(Default)]
pub(crate) struct State {
    /// Slug to public link of the person's published setups. None until read, and when the Gateway has no catalog.
    setups: Option<BTreeMap<String, Option<String>>>,
    /// Publishes started on this page, by skill id.
    started: BTreeMap<String, Published>,
}

/// What a skill's publish control shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    /// The Gateway has no catalog, or the list is not read yet.
    Hidden,
    Ready,
    Busy,
    /// Published, with its public link when the person has a handle.
    Live(Option<String>),
    /// The last press failed; the button stays.
    Failed(String),
}

impl State {
    pub(crate) fn mark(&self, skill: &Skill) -> Mark {
        match self.started.get(&skill.id) {
            Some(Published::Busy) => return Mark::Busy,
            Some(Published::Done(link)) => return Mark::Live(link.clone()),
            Some(Published::Failed(why)) if self.setups.is_some() => return Mark::Failed(why.clone()),
            _ => {}
        }
        match &self.setups {
            None => Mark::Hidden,
            Some(setups) => match setups.get(&skill.name) {
                Some(link) => Mark::Live(link.clone()),
                None => Mark::Ready,
            },
        }
    }

    pub(crate) fn published(&self, skill: &Skill) -> bool {
        matches!(self.mark(skill), Mark::Live(_))
    }
}

/// The setups in `GET /v1/profile/items`, by slug, with their public links.
pub(crate) fn setups(site: &str, value: &Value) -> BTreeMap<String, Option<String>> {
    value
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("kind").and_then(Value::as_str) == Some("setup"))
        .filter_map(|item| {
            let slug = item.get("slug")?.as_str()?.to_string();
            Some((slug, published_link(site, item)))
        })
        .collect()
}

impl SkillsPage {
    /// Reads which setups the person has published. A Gateway without the catalog hides Publish.
    pub(super) fn read_published(&mut self, cx: &mut Context<Self>) {
        let site = self.ctx.gateway.site_url();
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Get, nexus_client::profile::ITEMS.into(), None);
        fetch(cx, request, move |this, result, cx| {
            if !this.current() {
                return;
            }
            this.publishing.setups = result.ok().map(|value| setups(&site, &value));
            cx.notify();
        });
    }

    /// Publishes the open skill's latest version as a one-skill setup.
    pub(super) fn publish(&mut self, skill: Skill, cx: &mut Context<Self>) {
        if !self.current() || matches!(self.publishing.mark(&skill), Mark::Hidden | Mark::Busy | Mark::Live(_)) {
            return;
        }
        let body = publish_body(&Imported {
            name: skill.name.clone(),
            description: skill.description.clone(),
            id: skill.id.clone(),
            version: skill.latest_version,
        });
        self.publishing.started.insert(skill.id.clone(), Published::Busy);
        let site = self.ctx.gateway.site_url();
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Post, nexus_client::profile::ITEMS.into(), Some(body));
        fetch(cx, request, move |this, result, cx| {
            if !this.current() {
                return;
            }
            let state = match result {
                Ok(value) => {
                    let link = published_link(&site, &value);
                    if let Some(setups) = this.publishing.setups.as_mut() {
                        setups.insert(skill.name.clone(), link.clone());
                    }
                    Published::Done(link)
                }
                Err(error) => Published::Failed(publish_problem(error)),
            };
            this.publishing.started.insert(skill.id, state);
            cx.notify();
        });
        cx.notify();
    }
}

#[cfg(test)]
#[path = "skills_publish_tests.rs"]
mod tests;
