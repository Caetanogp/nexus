//! Long links in the Assistant's messages and a Code session's answers: neither draws a raw long URL. Before an answer
//! goes to the Markdown view, a bare URL, an `<url>` autolink and a link whose label is its own URL become a Markdown
//! link with a short label: the host and a short path, cut with an ellipsis, as the kit's `shortUrl`. The link still
//! opens the full URL. A Markdown link with its own label stays as it is, and code spans and fences stay as written.

use std::sync::LazyLock;

/// The most characters of a short link, as the kit's `SHORT_URL_CHARS`.
pub const SHORT_URL_CHARS: usize = 40;

/// A Markdown link or image, an `<url>` autolink, or a bare http(s) URL. A bare URL ends before closing punctuation,
/// so "see https://x.com." keeps its period.
static LINK: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(!?)\[([^\]\n]*)\]\(([^)\s]+)\)|<(https?://[^\s<>]+)>|(https?://[^\s<>()\[\]"'`]*[^\s<>()\[\]"'`.,;:!?*_~])"#,
    )
    .expect("a valid pattern")
});

/// An http(s) URL as a person reads it in a bubble: `github.com/nexus-xyz/nexus/pull/1`, or
/// `dev.nexus.inc/app…` when the path, query or fragment does not fit. Anything else is cut to `max` characters.
pub fn short_url(href: &str, max: usize) -> String {
    let Ok(url) = url::Url::parse(href) else {
        return clip(href, max);
    };
    let Some(host) = url.host_str() else {
        return clip(href, max);
    };
    let host = host.strip_prefix("www.").unwrap_or(host);
    let segments: Vec<&str> = url
        .path_segments()
        .map(|segments| segments.filter(|segment| !segment.is_empty()).collect())
        .unwrap_or_default();
    let mut label = host.to_string();
    let mut shown = 0;
    for segment in &segments {
        if label.chars().count() + 1 + segment.chars().count() > max {
            break;
        }
        label.push('/');
        label.push_str(segment);
        shown += 1;
    }
    // An empty `?` or `#` hides nothing, so it is not a cut. The query string is read by position, not by the url
    // crate's accessor: the desktop's API inventory (`api-requirement.mjs`) reads that call as a Gateway call.
    let search = &url[url::Position::BeforeQuery..url::Position::AfterQuery];
    let cut =
        shown < segments.len() || !search.is_empty() || url.fragment().is_some_and(|fragment| !fragment.is_empty());
    match (cut, shown) {
        (false, _) => clip(&label, max),
        (true, 0) => format!("{}/…", clip(&label, max)),
        (true, _) => format!("{label}…"),
    }
}

/// `text` cut to `max` characters, the last one an ellipsis.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// A label with Markdown's inline marks escaped, so `a_b_c` stays as it reads.
fn escaped(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for c in label.chars() {
        if matches!(c, '\\' | '*' | '_' | '~' | '`' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A link to `href` labelled by its short form.
fn short_link(href: &str) -> String {
    format!("[{}]({href})", escaped(&short_url(href, SHORT_URL_CHARS)))
}

/// An answer's Markdown with each long link shown short (the module's header says which).
pub fn short_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if let Some(open) = ["```", "~~~"].into_iter().find(|open| trimmed.starts_with(open)) {
            fence = Some(open);
            out.push_str(line);
            continue;
        }
        // Code spans stay as written: only the text between them is read.
        for (n, part) in line.split('`').enumerate() {
            if n > 0 {
                out.push('`');
            }
            if n % 2 == 1 {
                out.push_str(part);
            } else {
                out.push_str(&short_in(part));
            }
        }
    }
    out
}

/// One stretch of text outside code.
fn short_in(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for found in LINK.captures_iter(text) {
        let whole = found.get(0).expect("a match");
        out.push_str(&text[at..whole.start()]);
        at = whole.end();
        if let (Some(label), Some(href)) = (found.get(2), found.get(3)) {
            let image = !found[1].is_empty();
            let own = label.as_str().trim() == href.as_str()
                || label.as_str().starts_with("http://")
                || label.as_str().starts_with("https://");
            if !image && own && is_web(href.as_str()) {
                out.push_str(&short_link(href.as_str()));
            } else {
                out.push_str(whole.as_str());
            }
        } else if let Some(href) = found.get(4) {
            out.push_str(&short_link(href.as_str()));
        } else if let Some(href) = found.get(5) {
            // A URL inside a word (`xhttps://…`) or a path is not a link of its own.
            let before = text[..whole.start()].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '/' || c == '@') {
                out.push_str(whole.as_str());
            } else {
                out.push_str(&short_link(href.as_str()));
            }
        }
    }
    out.push_str(&text[at..]);
    out
}

fn is_web(href: &str) -> bool {
    href.starts_with("http://") || href.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONNECT: &str = "https://dev.nexus.inc/app?next=%2Fsettings%2Fconnectors%3Fopen%3Dgmail#gmail";

    #[test]
    fn a_url_reads_as_its_host_and_a_short_path() {
        assert_eq!(short_url(CONNECT, SHORT_URL_CHARS), "dev.nexus.inc/app…");
        assert_eq!(short_url("https://www.example.com/", SHORT_URL_CHARS), "example.com");
        assert_eq!(
            short_url("https://github.com/nexus-xyz/nexus/pull/23029", SHORT_URL_CHARS),
            "github.com/nexus-xyz/nexus/pull/23029"
        );
        assert_eq!(
            short_url(
                "https://tracker.example.com/team/issue/T-1234/show-long-links",
                SHORT_URL_CHARS
            ),
            "tracker.example.com/team/issue/T-1234…"
        );
        assert_eq!(
            short_url(
                "https://example.com/a-very-long-first-segment-that-does-not-fit-at-all",
                SHORT_URL_CHARS
            ),
            "example.com/…"
        );
    }

    #[test]
    fn a_bare_url_becomes_a_short_link_that_opens_the_full_url() {
        assert_eq!(
            short_links(&format!("Conéctala aquí: {CONNECT}")),
            format!("Conéctala aquí: [dev.nexus.inc/app…]({CONNECT})")
        );
        assert_eq!(
            short_links("See https://example.com/a."),
            "See [example.com/a](https://example.com/a)."
        );
        assert_eq!(
            short_links(&format!("<{CONNECT}>")),
            format!("[dev.nexus.inc/app…]({CONNECT})")
        );
        assert_eq!(
            short_links("https://github.com/a_b/c_d"),
            "[github.com/a\\_b/c\\_d](https://github.com/a_b/c_d)"
        );
    }

    #[test]
    fn a_labelled_link_keeps_its_label_and_one_labelled_by_its_url_reads_short() {
        assert_eq!(
            short_links("[the issue](https://tracker.example.com/x/issue/T-1)"),
            "[the issue](https://tracker.example.com/x/issue/T-1)"
        );
        assert_eq!(
            short_links(&format!("[{CONNECT}]({CONNECT})")),
            format!("[dev.nexus.inc/app…]({CONNECT})")
        );
        assert_eq!(
            short_links("![a chart](https://example.com/c.png)"),
            "![a chart](https://example.com/c.png)"
        );
    }

    #[test]
    fn code_and_words_stay_as_written() {
        let fenced = "```\ncurl https://example.com/a/b\n```\nThen https://example.com/a";
        assert_eq!(
            short_links(fenced),
            "```\ncurl https://example.com/a/b\n```\nThen [example.com/a](https://example.com/a)"
        );
        assert_eq!(
            short_links("Run `open https://example.com/x` now"),
            "Run `open https://example.com/x` now"
        );
        assert_eq!(short_links("xhttps://example.com"), "xhttps://example.com");
        assert_eq!(short_links("No links here."), "No links here.");
    }
}
