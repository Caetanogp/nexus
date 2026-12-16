//! Stacked replies' rules: a passage of an answer with the person's reply to it, the message a stack sends, and a
//! sent message cut back into its quotes and its text. The app's `workspace/stacked_replies.rs` keeps the reply box
//! and the chips.

use gpui_kit::Hsla;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::cite;

/// A passage of an answer and the person's reply to it, waiting over the composer.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: u64,
    pub quote: String,
    pub text: String,
}

/// A chip's words: the passage on one line, in curly quotes.
pub fn chip_label(quote: &str) -> String {
    format!(
        "\u{201c}{}\u{201d}",
        quote.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

/// A chip's fill: the person's own messages' (`bubble`), so a stacked reply reads as their words, apart from the
/// composer's raised box in both themes. The hover fill read as the composer's own (#232325 on #212123 in dark).
pub fn chip_fill(palette: Palette) -> Hsla {
    palette.bubble
}

/// The message the stack and the composer's text send: each passage as a Markdown quote with its reply under it, then
/// the composer's text. Empty when there is nothing to send.
pub fn message(replies: &[Reply], draft: &str) -> String {
    let mut parts: Vec<String> = replies
        .iter()
        .filter_map(|reply| {
            let quote = cite::quote_block(&reply.quote);
            let text = reply.text.trim();
            match (quote.is_empty(), text.is_empty()) {
                (true, true) => None,
                (true, false) => Some(text.to_string()),
                (false, true) => Some(quote),
                (false, false) => Some(format!("{quote}\n\n{text}")),
            }
        })
        .collect();
    let draft = draft.trim();
    if !draft.is_empty() {
        parts.push(draft.to_string());
    }
    parts.join("\n\n")
}

/// A sent message cut into what it quotes and what it says, in order, for its bubble: runs of `>` lines are quotes
/// (without their `>`), the rest is text. Blank lines between parts go; a fenced code block is never a quote. One
/// text part when the message quotes nothing.
pub fn segments(text: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, Vec<&str>)> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        }
        let (quote, body) = match trimmed.strip_prefix('>') {
            Some(rest) if !fenced => (true, rest.strip_prefix(' ').unwrap_or(rest)),
            _ => (false, line),
        };
        match out.last_mut() {
            Some((kind, lines)) if *kind == quote => lines.push(body),
            _ => out.push((quote, vec![body])),
        }
    }
    out.into_iter()
        .map(|(quote, lines)| (quote, lines.join("\n").trim_matches('\n').trim_end().to_string()))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(id: u64, quote: &str, text: &str) -> Reply {
        Reply {
            id,
            quote: quote.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_stack_sends_each_passage_quoted_over_its_reply_then_the_draft() {
        let stack = [
            reply(1, "The brand README is stale.", "Yes, we should fix this"),
            reply(2, "\u{201c}Gentle contrast\u{201d} needs a floor.", " Sounds good \n"),
        ];
        assert_eq!(
            message(&stack, ""),
            "> The brand README is stale.\n\nYes, we should fix this\n\n\
             > \u{201c}Gentle contrast\u{201d} needs a floor.\n\nSounds good"
        );
        assert_eq!(
            message(&stack[..1], "  And ship it.\n"),
            "> The brand README is stale.\n\nYes, we should fix this\n\nAnd ship it."
        );
    }

    #[test]
    fn a_passage_without_a_reply_goes_alone_and_an_empty_stack_leaves_the_draft() {
        assert_eq!(
            message(&[reply(1, "line one\nline two", "  ")], ""),
            "> line one\n> line two"
        );
        assert_eq!(message(&[], " draft "), "draft");
        assert_eq!(message(&[], ""), "");
    }

    #[test]
    fn a_chip_shows_the_passage_on_one_line_in_curly_quotes() {
        assert_eq!(
            chip_label("The brand\n README  is stale."),
            "\u{201c}The brand README is stale.\u{201d}"
        );
    }

    #[test]
    fn a_bubble_splits_quotes_from_replies_in_order() {
        let sent = message(
            &[
                reply(1, "The brand README is stale.", "Yes, we should fix this"),
                reply(2, "About ten other docs.", "Yes, let's do as you propose"),
            ],
            "",
        );
        assert_eq!(
            segments(&sent),
            vec![
                (true, "The brand README is stale.".to_string()),
                (false, "Yes, we should fix this".to_string()),
                (true, "About ten other docs.".to_string()),
                (false, "Yes, let's do as you propose".to_string()),
            ]
        );
    }

    #[test]
    fn a_bubble_keeps_paragraphs_and_never_quotes_inside_a_code_fence() {
        assert_eq!(
            segments("> a\n>\n> b\n\nfirst\n\nsecond"),
            vec![(true, "a\n\nb".to_string()), (false, "first\n\nsecond".to_string())]
        );
        assert_eq!(
            segments("```\n> not a quote\n```"),
            vec![(false, "```\n> not a quote\n```".to_string())]
        );
        assert_eq!(segments("plain"), vec![(false, "plain".to_string())]);
    }
}
