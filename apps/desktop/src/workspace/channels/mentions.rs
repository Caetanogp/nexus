//! Board resolves a typed @handle to an exact actor. Keep that identity in storage,
//! but show a readable label in the transcript, clipboard, results and composer.
use super::Channels;
use crate::palette::Palette;
use regex::Regex;
use std::sync::LazyLock;

/// Match Board's inline and fenced code exclusion before looking for actor references.
/// Unknown IDs are never used as names. In an edit we must keep an unresolved ID intact.
fn render<'a>(
    source: &str,
    lookup: impl Fn(&str) -> Option<&'a str>,
    style: Option<(Palette, &str)>,
    editing: bool,
) -> String {
    if !source.contains("@[") {
        return source.to_owned();
    }
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s:```.*?```|~~~.*?~~~)|`[^`\n]*`|@\[((?:nexus|slack):user:[^\s\]]+)\]")
            .expect("Board actor and code tokens")
    });
    let mut output = String::with_capacity(source.len());
    let mut start = 0;
    for hit in TOKENS.captures_iter(source) {
        let Some(actor) = hit.get(1) else { continue };
        let full = hit.get(0).expect("matched actor");
        if source[..full.start()].ends_with(|c: char| c.is_alphanumeric() || "_@.-\\".contains(c)) {
            continue;
        }
        // Never inject markup from a workspace profile into message Markdown.
        let handle = lookup(actor.as_str()).filter(|s| {
            !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_alphanumeric() || "._-+/".contains(c))
        });
        if editing && handle.is_none() {
            continue;
        }
        output.push_str(&source[start..full.start()]);
        let name = handle.unwrap_or("member");
        if let Some((palette, me)) = style {
            let strength = if actor.as_str() == me { 0.105 } else { 0.075 };
            let fill = palette.background.blend(palette.strong.opacity(strength));
            let rgb = u32::from(fill.to_rgb()) >> 8;
            output.push_str(&format!("<mark color=\"#{rgb:06x}\">@{name}</mark>"));
        } else {
            output.push('@');
            output.push_str(name);
        }
        start = full.end();
    }
    output.push_str(&source[start..]);
    output
}

impl Channels {
    fn mention_handle(&self, actor: &str) -> Option<&str> {
        if let Some(id) = actor.strip_prefix("nexus:user:")
            && let Some(handle) = self.session.as_ref().and_then(|s| s.handles.get(id))
        {
            return Some(handle);
        }
        self.roots
            .iter()
            .flat_map(|r| std::iter::once(&r.message).chain(r.last.iter()))
            .chain(self.thread.iter())
            .find(|msg| msg.by.actor == actor)
            .and_then(|msg| msg.author.as_ref())
            .map(|a| a.handle.as_str())
    }

    pub(super) fn readable(&self, source: &str) -> String {
        render(source, |id| self.mention_handle(id), None, false)
    }

    pub(super) fn markdown(&self, source: &str, p: Palette) -> String {
        let me = self.session.as_ref().map_or("", |s| s.actor.as_str());
        let mut body = render(source, |id| self.mention_handle(id), Some((p, me)), false);
        if self.session_channel()
            && let Some(range) = super::sessions::tag_range(&body)
        {
            let fill = p.background.blend(p.strong.opacity(0.085));
            let rgb = u32::from(fill.to_rgb()) >> 8;
            body.insert_str(range.end, "</mark>");
            body.insert_str(range.start, &format!("<mark color=\"#{rgb:06x}\">"));
        }
        body
    }

    pub(super) fn editable(&self, source: &str) -> String {
        render(source, |id| self.mention_handle(id), None, true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Palette, render};

    fn lookup(actor: &str) -> Option<&'static str> {
        match actor {
            "nexus:user:usr_1" => Some("ana"),
            "nexus:user:usr_2" => Some("mika"),
            "slack:user:U2" => Some("sam"),
            "nexus:user:bad" => Some("<img src=evil>"),
            _ => None,
        }
    }

    #[test]
    fn display_preserves_markdown_code_and_never_inserts_markup_from_profiles() {
        let example = "`@[nexus:user:usr_2]`\n```ts\n@[nexus:user:usr_1]\n```";
        let source = format!("Olá **@[nexus:user:usr_1]**, @[slack:user:U2] & @[nexus:user:bad].\n{example}");
        assert_eq!(
            render(&source, lookup, None, false),
            format!("Olá **@ana**, @sam & @member.\n{example}")
        );
        let html = render(
            &source,
            lookup,
            Some((Palette::solid_for(false), "nexus:user:usr_1")),
            false,
        );
        assert!(html.contains(">@ana</mark>") && html.contains(">@sam</mark>"));
        assert!(html.ends_with(example) && !html.contains("<img"));
        assert_eq!(
            render("@[nexus:user:absent]", lookup, None, true),
            "@[nexus:user:absent]"
        );
    }
}
