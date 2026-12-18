use core::prelude::v1::test;
use std::fs;

use gpui_kit::*;

use super::Files;
use super::vim::{Command, Key, Vim};
use crate::Place;

/// Keys as a person types them: characters, and `<esc>`, `<c-r>`, `<enter>` or `<left>`.
fn keys(typed: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut rest = typed;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
        {
            keys.push(match &rest[1..end] {
                "esc" => Key::Escape,
                "c-r" => Key::Redo,
                "enter" => Key::Edit,
                "left" => Key::Arrow('h'),
                other => panic!("no key {other}"),
            });
            rest = &rest[end + 1..];
        } else {
            keys.push(Key::Char(c));
            rest = &rest[c.len_utf8()..];
        }
    }
    keys
}

/// Type `typed` over `text`, where `|` marks the caret, as the editor would apply each step. Answers the text with
/// `|` at the caret, or `[` and `]` around a selection.
fn vim(text: &str, typed: &str) -> String {
    let mut vim = Vim::default();
    let caret = text.find('|').expect("a caret");
    let mut buffer = text.replacen('|', "", 1);
    let mut selection = (caret..caret, false);
    for key in keys(typed) {
        let step = vim.key(key, &buffer, selection.0.clone(), selection.1);
        if step.pass {
            if let Key::Char(c) = key {
                buffer.replace_range(selection.0.clone(), c.encode_utf8(&mut [0; 4]));
                let at = selection.0.start + c.len_utf8();
                selection = (at..at, false);
            }
            continue;
        }
        if let Some((range, with)) = step.edit {
            buffer.replace_range(range, &with);
        }
        if let Some(select) = step.select {
            selection = select;
        }
    }
    let range = selection.0;
    if range.is_empty() {
        buffer.insert(range.start, '|');
    } else {
        buffer.insert(range.end, ']');
        buffer.insert(range.start, '[');
    }
    buffer
}

#[test]
fn h_and_l_stay_on_the_line() {
    assert_eq!(vim("ab|cd", "h"), "a|bcd");
    assert_eq!(vim("|abcd", "h"), "|abcd");
    assert_eq!(vim("|abcd", "3l"), "abc|d");
    assert_eq!(
        vim("abc|d\nx", "l"),
        "abc|d\nx",
        "Normal mode stops on the last character"
    );
    assert_eq!(vim("ab|cd", "<left>"), "a|bcd", "an arrow is its motion");
}

#[test]
fn j_and_k_keep_the_column_over_a_short_line() {
    assert_eq!(vim("abc|d\nx\nabcd", "jj"), "abcd\nx\nabc|d");
    assert_eq!(vim("abcd\nx\nab|cd", "2k"), "ab|cd\nx\nabcd");
    assert_eq!(vim("|ab", "k"), "|ab");
    assert_eq!(vim("a|b\r\ncd", "j"), "ab\r\nc|d", "a CRLF line break is not a column");
}

#[test]
fn word_motions_tell_words_from_punctuation_and_words_from_blanks() {
    assert_eq!(vim("|foo.bar baz", "w"), "foo|.bar baz");
    assert_eq!(vim("|foo.bar baz", "W"), "foo.bar |baz");
    assert_eq!(vim("|foo.bar baz", "e"), "fo|o.bar baz");
    assert_eq!(vim("fo|o.bar baz", "e"), "foo|.bar baz");
    assert_eq!(vim("|foo.bar baz", "E"), "foo.ba|r baz");
    assert_eq!(vim("foo.bar b|az", "b"), "foo.bar |baz");
    assert_eq!(vim("foo.bar |baz", "b"), "foo.|bar baz");
    assert_eq!(vim("foo.bar |baz", "B"), "|foo.bar baz");
    assert_eq!(vim("|a b c d", "2w"), "a b |c d");
    assert_eq!(vim("|a\n\nb", "w"), "a\n|\nb", "an empty line is a word");
    assert_eq!(vim("a\n\n|b", "b"), "a\n|\nb");
}

#[test]
fn line_motions_go_to_its_start_first_character_and_end() {
    assert_eq!(vim("  ab|c", "0"), "|  abc");
    assert_eq!(vim("  ab|c", "^"), "  |abc");
    assert_eq!(vim("|  abc\nde", "$"), "  ab|c\nde");
    assert_eq!(vim("|abc\nde", "2$"), "abc\nd|e");
    assert_eq!(
        vim("ab|c\nlonger", "$j"),
        "abc\nlonge|r",
        "after $, j keeps to the line's end"
    );
}

#[test]
fn gg_and_g_go_to_a_line_or_the_counted_one() {
    assert_eq!(vim("a\n b\n|c", "gg"), "|a\n b\nc");
    assert_eq!(vim("|a\n b\nc", "G"), "a\n b\n|c");
    assert_eq!(vim("|a\n b\nc", "2G"), "a\n |b\nc");
    assert_eq!(vim("a\n b\n|c", "2gg"), "a\n |b\nc");
}

#[test]
fn find_and_till_repeat_with_semicolon_and_comma() {
    assert_eq!(vim("|a,b,c,d", "f,"), "a|,b,c,d");
    assert_eq!(vim("|a,b,c,d", "2f,"), "a,b|,c,d");
    assert_eq!(vim("|a,b,c,d", "f,;"), "a,b|,c,d");
    assert_eq!(vim("|a,b,c,d", "f,;,"), "a|,b,c,d");
    assert_eq!(vim("a,b,c|d", "F,"), "a,b|,cd");
    assert_eq!(vim("a,b,c|d", "T,"), "a,b,|cd");
    assert_eq!(vim("|ab,c,d", "t,"), "a|b,c,d");
    assert_eq!(
        vim("|ab,c,d", "t,;"),
        "ab,|c,d",
        "; steps past the character a t stopped at"
    );
    assert_eq!(vim("|abc\nx,", "f,"), "|abc\nx,", "f stays on the line");
}

#[test]
fn percent_jumps_to_the_matching_bracket() {
    assert_eq!(vim("|f(a[b]c)", "%"), "f(a[b]c|)");
    assert_eq!(vim("f(a[b]c|)", "%"), "f|(a[b]c)");
    assert_eq!(vim("f(a|[b]c)", "%"), "f(a[b|]c)");
    assert_eq!(vim("|abc", "%"), "|abc");
}

#[test]
fn d_deletes_over_a_motion() {
    assert_eq!(vim("|foo bar", "dw"), "|bar");
    assert_eq!(
        vim("foo |bar\nbaz", "dw"),
        "foo| \nbaz",
        "dw stops at the end of the line"
    );
    assert_eq!(vim("|a b c", "d2w"), "|c");
    assert_eq!(vim("|a b c", "2dw"), "|c");
    assert_eq!(vim("|foo bar", "de"), "| bar");
    assert_eq!(vim("foo b|ar", "db"), "foo |ar");
    assert_eq!(vim("ab|cd", "d$"), "a|b");
    assert_eq!(vim("ab|cd", "d0"), "|cd");
    assert_eq!(vim("|a,b", "df,"), "|b");
    assert_eq!(vim("|ab,c", "dt,"), "|,c");
    assert_eq!(vim("|(a)b", "d%"), "|b");
    assert_eq!(vim("ab|cd", "dh"), "a|cd");
    assert_eq!(vim("ab|cd", "dl"), "ab|d");
}

#[test]
fn d_takes_whole_lines_twice_or_over_a_line_motion() {
    assert_eq!(vim("a\n|b\nc", "dd"), "a\n|c");
    assert_eq!(
        vim("a\n  |b", "dd"),
        "|a",
        "the last line takes the line break before it"
    );
    assert_eq!(vim("|a\nb\nc", "2dd"), "|c");
    assert_eq!(vim("|a\n  b\nc", "dj"), "|c");
    assert_eq!(vim("a\n|b\nc", "dk"), "|c");
    assert_eq!(vim("a\n|b\nc", "dG"), "|a");
    assert_eq!(vim("a\nb\n|c", "dgg"), "|");
    assert_eq!(vim("a\r\n|b\r\nc", "dd"), "a\r\n|c");
}

#[test]
fn x_deletes_characters_and_keeps_the_cursor_on_the_line() {
    assert_eq!(vim("|abc", "x"), "|bc");
    assert_eq!(vim("|abc", "2x"), "|c");
    assert_eq!(vim("ab|c\nd", "x"), "a|b\nd");
    assert_eq!(vim("a\n|\nb", "x"), "a\n|\nb", "an empty line has nothing to delete");
}

#[test]
fn c_changes_and_enters_insert_mode() {
    assert_eq!(vim("|foo bar", "cwx<esc>"), "|x bar", "cw changes to the word's end");
    assert_eq!(vim("fo|o bar", "cwx<esc>"), "fo|x bar");
    assert_eq!(vim("|foo bar", "c$x<esc>"), "|x");
    assert_eq!(vim("  a|b\nc", "ccx<esc>"), "  |x\nc", "cc keeps the indent");
    assert_eq!(vim("|ab c", "cex"), "x| c");
}

#[test]
fn y_yanks_and_p_pastes_after_and_capital_p_before() {
    assert_eq!(vim("|a\nb", "yyp"), "a\n|a\nb");
    assert_eq!(vim("a\n|b", "yyP"), "a\n|b\nb");
    assert_eq!(
        vim("a\n|b", "yyp"),
        "a\nb\n|b",
        "below the last line, which has no line break"
    );
    assert_eq!(
        vim("|ab cd", "ywP"),
        "ab| ab cd",
        "the caret ends on the last pasted character"
    );
    assert_eq!(vim("|abc", "xp"), "b|ac");
    assert_eq!(vim("|abc", "x2p"), "ba|ac");
    assert_eq!(vim("ab|c", "y0"), "|abc", "y moves to the start of what it took");
    assert_eq!(vim("|abc", "p"), "|abc", "nothing to paste");
}

#[test]
fn insert_keys_put_the_caret_where_vim_does() {
    assert_eq!(vim("a|bc", "iX<esc>"), "a|Xbc");
    assert_eq!(vim("a|bc", "aX<esc>"), "ab|Xc");
    assert_eq!(vim("  a|b", "IX<esc>"), "  |Xab");
    assert_eq!(vim("a|b", "AX<esc>"), "ab|X");
    assert_eq!(vim("  a|b\nc", "oX<esc>"), "  ab\n  |X\nc");
    assert_eq!(vim("  a|b", "OX<esc>"), "  |X\n  ab");
    assert_eq!(
        vim("a|b", "i<esc>"),
        "|ab",
        "Esc steps back onto the last typed character"
    );
}

#[test]
fn visual_modes_select_and_operate() {
    assert_eq!(vim("|abc", "vl"), "[ab]c");
    assert_eq!(vim("ab|c", "vh"), "a[bc]");
    assert_eq!(vim("|abc", "vld"), "|c");
    assert_eq!(vim("|abc", "vlxp"), "ca|b");
    assert_eq!(vim("|abc", "vly"), "|abc");
    assert_eq!(vim("|abc", "vlcX<esc>"), "|Xc");
    assert_eq!(vim("|ab\ncd", "vjd"), "|d");
    assert_eq!(vim("a|bc", "vl<esc>"), "ab|c");
    assert_eq!(vim("a\n|b\nc", "V"), "a\n[b\n]c");
    assert_eq!(vim("a\n|b\nc", "Vd"), "a\n|c");
    assert_eq!(vim("a\n|b\nc", "Vkd"), "|c");
    assert_eq!(vim("a\n|b\nc", "Vv"), "a\n[b]\nc", "v switches to characters");
    assert_eq!(vim("a\n|b\nc", "VV"), "a\n|b\nc");
}

#[test]
fn normal_mode_keys_never_type() {
    assert_eq!(vim("|abc", "zq!"), "|abc");
    assert_eq!(vim("|abc", "<enter>"), "|abc");
    let mut vim = Vim::default();
    assert!(!vim.key(Key::Char('z'), "abc", 0..0, false).pass);
    assert!(
        vim.key(Key::Escape, "abc", 0..0, false).pass,
        "Esc with nothing pending is the editor's"
    );
    vim.key(Key::Char('i'), "abc", 0..0, false);
    assert!(vim.key(Key::Char('z'), "abc", 0..0, false).pass, "Insert mode types");
    assert!(vim.key(Key::Edit, "abc", 0..0, false).pass);
    assert!(vim.key(Key::Arrow('h'), "abc", 0..0, false).pass);
}

#[test]
fn u_and_ctrl_r_ask_the_editor_to_undo_and_redo() {
    let mut vim = Vim::default();
    assert_eq!(vim.key(Key::Char('u'), "abc", 0..0, false).command, Some(Command::Undo));
    assert_eq!(vim.key(Key::Redo, "abc", 0..0, false).command, Some(Command::Redo));
    assert_eq!(
        vim.key(Key::Char('/'), "abc", 0..0, false).command,
        Some(Command::Search)
    );
}

#[test]
fn a_selection_made_with_the_mouse_is_visual_mode() {
    let mut vim = Vim::default();
    let step = vim.key(Key::Char('d'), "abcd", 1..3, false);
    assert_eq!(step.edit, Some((1..3, String::new())));
    assert_eq!(vim.label(), "-- NORMAL --");
}

#[test]
fn the_mode_line_shows_the_mode_and_pending_keys() {
    let mut vim = Vim::default();
    assert_eq!(vim.label(), "-- NORMAL --");
    vim.key(Key::Char('2'), "abc", 0..0, false);
    vim.key(Key::Char('d'), "abc", 0..0, false);
    assert_eq!(vim.label(), "-- NORMAL --  2d");
    vim.key(Key::Escape, "abc", 0..0, false);
    vim.key(Key::Char('V'), "abc", 0..0, false);
    assert_eq!(vim.label(), "-- VISUAL LINE --");
}

#[gpui_kit::test]
fn normal_mode_keys_edit_and_never_type_into_the_ide_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Light,
            WindowAppearance::Light,
        )));
    });
    let (files, cx) = cx.add_window_view(|window, cx| {
        let place = Place::Here(Ok(crate::code::SessionFolder {
            path: dir.path().to_path_buf(),
            base: None,
        }));
        Files::new(place, window, cx)
    });
    files.update_in(cx, |files, window, cx| {
        files.set_ide(true, cx);
        files.open_at("first.rs".into(), None, window, cx);
    });
    cx.run_until_parked();
    let view = files.read_with(cx, |files, _| files.fixture_preview().unwrap());
    let editor = view.read_with(cx, |view, _| view.editable_code().cloned().expect("an editable file"));
    let text = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.value().to_string());
    editor.update_in(cx, |editor, window, cx| {
        editor.set_selected_range(0..0, cx);
        editor.focus(window, cx);
    });
    cx.update(|_, cx| {
        let settings = nexus_desktop_core::settings::Settings {
            vim_mode: Some(true),
            ..Default::default()
        };
        crate::services::desktop_settings::Changed::publish(&settings, cx);
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("j k x");
    assert_eq!(text(cx), "n first() {}\n", "x deletes; j and k type nothing");
    assert_eq!(files.read_with(cx, |files, _| files.vim.label()), "-- NORMAL --");
    cx.simulate_keystrokes("i");
    cx.simulate_input("f");
    assert_eq!(text(cx), "fn first() {}\n", "Insert mode types");
    cx.simulate_keystrokes("escape w d w");
    assert_eq!(text(cx), "fn () {}\n");
    assert!(cx.debug_bounds("vim-mode").is_some(), "the mode line shows");
}
