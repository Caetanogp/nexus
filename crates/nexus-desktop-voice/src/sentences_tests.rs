use super::*;

/// `text` streamed in pieces of `size` characters: the sentences in the order they completed, and after which piece.
fn streamed(text: &str, size: usize) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut splitter = Splitter::default();
    let mut out = Vec::new();
    for (k, piece) in chars.chunks(size).enumerate() {
        let piece: String = piece.iter().collect();
        out.extend(splitter.push(&piece).into_iter().map(|sentence| (k, sentence)));
    }
    out.extend(splitter.finish().into_iter().map(|sentence| (usize::MAX, sentence)));
    out
}

fn texts(found: Vec<(usize, String)>) -> Vec<String> {
    found.into_iter().map(|(_, sentence)| sentence).collect()
}

#[test]
fn sentences_end_at_their_stop_before_a_space_and_at_a_line_break() {
    assert_eq!(
        split("Sure! The build passed. Is that all? Yes… Done\nNext line"),
        [
            "Sure!",
            "The build passed.",
            "Is that all?",
            "Yes…",
            "Done",
            "Next line"
        ]
    );
    // A closing quote, bracket or emphasis stays with its sentence.
    assert_eq!(
        split("**Booked.** He said \"yes.\" (Then left.) Fine."),
        ["**Booked.**", "He said \"yes.\"", "(Then left.)", "Fine."]
    );
}

#[test]
fn numbers_abbreviations_urls_code_and_list_numbers_do_not_end_a_sentence() {
    assert_eq!(
        split("It costs 3.5 dollars, or $1,000. Next."),
        ["It costs 3.5 dollars, or $1,000.", "Next."]
    );
    assert_eq!(
        split("Bring a gift, e.g. flowers. Ask Dr. Smith. See J. R. Tolkien. It is approx. five."),
        [
            "Bring a gift, e.g. flowers.",
            "Ask Dr. Smith.",
            "See J. R. Tolkien.",
            "It is approx. five."
        ]
    );
    assert_eq!(
        split("Open https://nexus.example/a.b?c=d. Then run `ls -a. foo` now."),
        ["Open https://nexus.example/a.b?c=d.", "Then run `ls -a. foo` now."]
    );
    assert_eq!(
        split("1. First step. Then more.\n2. Second"),
        ["1. First step.", "Then more.", "2. Second"]
    );
}

#[test]
fn a_code_block_and_a_table_are_one_piece_each() {
    let text = "Run this:\n\n```sh\nls. -a\necho hi. there\n```\n| a | b |\n| - | - |\n| 1 | 2 |\nAfter it.";
    assert_eq!(
        split(text),
        [
            "Run this:",
            "```sh\nls. -a\necho hi. there\n```",
            "| a | b |\n| - | - |\n| 1 | 2 |",
            "After it."
        ]
    );
    assert_eq!(
        split(text).iter().map(|piece| spoken(piece)).collect::<Vec<_>>(),
        [
            "Run this:",
            "The code is in the thread.",
            "The table is in the thread.",
            "After it."
        ]
    );
}

#[test]
fn a_long_clause_is_cut_at_its_next_clause_mark() {
    let long = "word ".repeat(45); // 225 characters, no stop.
    let text = format!("{long}and more, then the rest; with the end.");
    let found = split(&text);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].ends_with("and more,"), "{found:?}");
    assert_eq!(found[1], "then the rest; with the end.");
    // A short sentence keeps its commas.
    assert_eq!(split("One, two; three: four."), ["One, two; three: four."]);
}

#[test]
fn streamed_a_character_at_a_time_each_sentence_completes_as_soon_as_it_can() {
    let text = "Sure. The Uber is about 64.50 dollars, e.g. with tip. Want it?";
    for size in [1, 2, 3, 7, 100] {
        assert_eq!(
            texts(streamed(text, size)),
            ["Sure.", "The Uber is about 64.50 dollars, e.g. with tip.", "Want it?"],
            "pieces of {size}"
        );
    }
    // "Sure." is whole once the next sentence's first letter came: before the answer ends.
    let found = streamed(text, 1);
    assert_eq!(found[0].0, "Sure. T".chars().count() - 1);
    // A stop at the end of what came waits: "3." may be "3.5".
    let mut splitter = Splitter::default();
    assert!(splitter.push("It is 3.").is_empty());
    assert!(splitter.push("5 now").is_empty());
    assert_eq!(splitter.finish(), ["It is 3.5 now"]);
}

#[test]
fn spoken_reads_out_each_pieces_markdown_without_stray_marks() {
    assert_eq!(spoken("**Booked.**"), "Booked.");
    assert_eq!(spoken("See [the place](https://x.example)."), "See the place.");
    assert_eq!(spoken("- Ana said yes"), "Ana said yes.");
    // A cut inside emphasis leaves one half of the marks.
    assert_eq!(spoken("**This is."), "This is.");
    assert_eq!(spoken("<div></div>"), "");
}
