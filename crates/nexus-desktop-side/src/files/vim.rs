//! Vim mode for the IDE editor: Normal, Insert, Visual and Visual line modes, motions with counts, and the `d`, `c`
//! and `y` operators. Plain state over the editor's text and selection, so the rules test without a window.
//! `vim_keys.rs` feeds it keys and applies each [`Step`]. It follows Vim's documented behavior (`:help motion.txt`,
//! `:help change.txt`), and copies no other editor's code.

use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

mod motion;
use motion::Find;

/// Counts stop here, so a long run of digits cannot stall the editor.
const MAX_COUNT: usize = 9_999;
/// The most text one paste inserts.
const MAX_PASTE: usize = 1 << 20;

/// A key as vim reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A typed character.
    Char(char),
    /// An arrow key, as its motion (`h`, `j`, `k` or `l`). Insert mode leaves it to the editor.
    Arrow(char),
    Escape,
    /// Ctrl-R.
    Redo,
    /// Enter, Tab, Backspace or Delete: they edit in Insert mode, and do nothing in the other modes.
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

/// An editor command that a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
    Search,
}

/// What the editor does with one key.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// The editor handles the key as it does without vim.
    pub pass: bool,
    /// Replace these bytes of the text.
    pub edit: Option<(Range<usize>, String)>,
    /// Then select this range of the text after the edit; `true` puts the caret at its start.
    pub select: Option<(Range<usize>, bool)>,
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Down,
    Up,
    WordStart(bool),
    WordEnd(bool),
    WordBack(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    FirstLine,
    LastLine,
    Find(Find),
    /// `;`, or `,` (reversed).
    Again(bool),
    Bracket,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Move(Motion),
    /// None: the operator twice (`dd`), or on Visual mode's selection.
    Operate(Operator, Option<Motion>),
    Other(char),
}

enum Parse<T> {
    Need,
    Bad,
    Done(T),
}

/// How an operator takes the text up to where a motion lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    Exclusive,
    Inclusive,
    Lines,
}

#[derive(Debug, Default)]
struct Register {
    text: String,
    lines: bool,
}

#[derive(Debug, Default)]
pub struct Vim {
    mode: Mode,
    /// The keys of a command still being typed, such as `2d`.
    keys: String,
    /// Visual mode's fixed end; `head` is the cursor.
    anchor: usize,
    head: usize,
    /// The column `j` and `k` keep; `usize::MAX` after `$`.
    column: Option<usize>,
    register: Register,
    last_find: Option<Find>,
    /// The selection the last step left, to tell a click or an editor command from it.
    shown: Option<(Range<usize>, bool)>,
}

impl Vim {
    /// The editor's status line: the mode, and the keys of a command still being typed.
    pub fn label(&self) -> String {
        let mode = match self.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "VISUAL LINE",
        };
        format!("-- {mode} --  {}", self.keys).trim_end().to_owned()
    }

    /// Start over in Normal mode, as for another file. The register and the last `f` stay.
    pub fn reset(&mut self) {
        *self = Vim {
            register: std::mem::take(&mut self.register),
            last_find: self.last_find,
            ..Vim::default()
        };
    }

    /// Read one key against the editor's text and selection (`reversed`: the caret is at its start).
    pub fn key(&mut self, key: Key, text: &str, selection: Range<usize>, reversed: bool) -> Step {
        let selection = motion::floor(text, selection.start)..motion::floor(text, selection.end);
        if self.mode == Mode::Insert {
            if key != Key::Escape {
                return Step {
                    pass: true,
                    ..Step::default()
                };
            }
            let caret = if reversed { selection.start } else { selection.end };
            self.mode = Mode::Normal;
            let caret = if caret > motion::line_start(text, caret) {
                motion::prev(text, caret)
            } else {
                caret
            };
            return self.cursor(text, caret);
        }
        self.sync(text, selection, reversed);
        let key = match key {
            Key::Char(c) | Key::Arrow(c) => c,
            Key::Escape if self.keys.is_empty() && self.mode == Mode::Normal => {
                return Step {
                    pass: true,
                    ..Step::default()
                };
            }
            Key::Escape => {
                self.keys.clear();
                self.mode = Mode::Normal;
                return self.cursor(text, self.head);
            }
            Key::Redo if self.mode == Mode::Normal && self.keys.is_empty() => return self.command(Command::Redo),
            Key::Redo | Key::Edit => {
                self.keys.clear();
                return Step::default();
            }
        };
        self.keys.push(key);
        match parse(&self.keys, self.mode != Mode::Normal) {
            Parse::Need => Step::default(),
            Parse::Bad => {
                self.keys.clear();
                Step::default()
            }
            Parse::Done((count, action)) => {
                self.keys.clear();
                self.run(text, count, action)
            }
        }
    }

    /// Follow a selection that the editor changed by itself: a click, a drag, or an undo.
    fn sync(&mut self, text: &str, selection: Range<usize>, reversed: bool) {
        if self.shown.as_ref() == Some(&(selection.clone(), reversed)) {
            return;
        }
        self.keys.clear();
        self.column = None;
        if selection.is_empty() {
            self.mode = Mode::Normal;
            self.head = motion::normal(text, selection.start);
        } else {
            let last = motion::prev(text, selection.end);
            (self.anchor, self.head) = if reversed {
                (last, selection.start)
            } else {
                (selection.start, last)
            };
            self.mode = Mode::Visual;
        }
        self.shown = Some((selection, reversed));
    }

    fn run(&mut self, text: &str, count: Option<usize>, action: Action) -> Step {
        match (self.mode, action) {
            (_, Action::Move(motion)) => {
                let Some((to, _)) = self.jump(text, self.head, motion, count, false) else {
                    return Step::default();
                };
                if self.mode == Mode::Normal {
                    self.cursor(text, to)
                } else {
                    self.head = to;
                    self.show_visual(text)
                }
            }
            (Mode::Normal, Action::Operate(op, motion)) => {
                let from = self.head;
                let taken = match motion {
                    Some(motion) => self.op_span(text, from, op, motion, count),
                    None => Some(lines(text, from, count.unwrap_or(1))),
                };
                match taken {
                    Some((range, lines)) => self.operate(text, op, range, lines, from),
                    None => Step::default(),
                }
            }
            (_, Action::Operate(op, _)) => {
                let (range, lines) = self.visual_range(text);
                let from = range.start;
                self.operate(text, op, range, lines, from)
            }
            (_, Action::Other(c)) => self.other(text, c, count.unwrap_or(1)),
        }
    }

    /// Where `motion` lands from `from`, and how an operator takes the text up to it. None: it cannot move.
    fn jump(
        &mut self,
        text: &str,
        from: usize,
        motion: Motion,
        count: Option<usize>,
        op: bool,
    ) -> Option<(usize, Span)> {
        use self::motion as m;
        let n = count.unwrap_or(1);
        let repeat = |step: &dyn Fn(usize) -> usize| (0..n).fold(from, |at, _| step(at));
        let column = self.column.take();
        Some(match motion {
            Motion::Left => (
                repeat(&|at| {
                    if at > m::line_start(text, at) {
                        m::prev(text, at)
                    } else {
                        at
                    }
                }),
                Span::Exclusive,
            ),
            Motion::Right => {
                let limit = if op {
                    m::line_end(text, from)
                } else {
                    m::last_char(text, from)
                };
                (repeat(&|at| m::next(text, at).min(limit).max(at)), Span::Exclusive)
            }
            Motion::Down | Motion::Up => {
                let line = m::line_of(text, from);
                let to = if motion == Motion::Down {
                    (line + n).min(m::last_line(text))
                } else {
                    line.saturating_sub(n)
                };
                if to == line {
                    return None;
                }
                let want = column.unwrap_or_else(|| m::column(text, from));
                self.column = Some(want);
                (m::at_column(text, m::nth_line(text, to), want), Span::Lines)
            }
            Motion::WordStart(big) => (repeat(&|at| m::word_start(text, at, big)), Span::Exclusive),
            Motion::WordEnd(big) => (repeat(&|at| m::word_end(text, at, big)), Span::Inclusive),
            Motion::WordBack(big) => (repeat(&|at| m::word_back(text, at, big)), Span::Exclusive),
            Motion::LineStart => (m::line_start(text, from), Span::Exclusive),
            Motion::FirstNonBlank => (m::first_non_blank(text, from), Span::Exclusive),
            Motion::LineEnd => {
                self.column = Some(usize::MAX);
                let line = (m::line_of(text, from) + n - 1).min(m::last_line(text));
                (m::last_char(text, m::nth_line(text, line)), Span::Inclusive)
            }
            Motion::FirstLine | Motion::LastLine => {
                let last = m::last_line(text);
                let line = match (count, motion) {
                    (Some(n), _) => (n - 1).min(last),
                    (None, Motion::FirstLine) => 0,
                    (None, _) => last,
                };
                (m::first_non_blank(text, m::nth_line(text, line)), Span::Lines)
            }
            Motion::Find(find) => {
                self.last_find = Some(find);
                (m::find(text, from, find, n, false)?, find_span(find))
            }
            Motion::Again(reverse) => {
                let mut find = self.last_find?;
                find.back ^= reverse;
                (m::find(text, from, find, n, true)?, find_span(find))
            }
            Motion::Bracket => (m::bracket(text, from)?, Span::Inclusive),
        })
    }

    /// The text an operator takes from `from` over `motion`, and whether it is whole lines.
    fn op_span(
        &mut self,
        text: &str,
        from: usize,
        op: Operator,
        motion: Motion,
        count: Option<usize>,
    ) -> Option<(Range<usize>, bool)> {
        if let Motion::WordStart(big) = motion
            && op == Operator::Change
            && motion::char_at(text, from).is_some_and(|c| !c.is_whitespace())
        {
            // `cw` on a word changes to its end, as `ce` does (`:help cw`).
            let end = (1..count.unwrap_or(1)).fold(motion::word_tail(text, from, big), |at, _| {
                motion::word_end(text, at, big)
            });
            return Some(span(text, from, end, Span::Inclusive));
        }
        let (mut to, kind) = self.jump(text, from, motion, count, true)?;
        if matches!(motion, Motion::WordStart(_)) && motion::line_of(text, to) > motion::line_of(text, from) {
            // A `w` that crosses a line stops at the end of the last word's line (`:help word`).
            let end = motion::line_end(text, motion::prev(text, motion::line_start(text, to)));
            if end > from {
                to = end;
            }
        }
        Some(span(text, from, to, kind))
    }

    fn operate(&mut self, text: &str, op: Operator, range: Range<usize>, lines: bool, from: usize) -> Step {
        self.mode = Mode::Normal;
        if range.is_empty() {
            return self.cursor(text, from);
        }
        let mut taken = text[range.clone()].to_owned();
        if lines && !taken.ends_with('\n') {
            taken.push_str(motion::eol(text));
        }
        self.register = Register { text: taken, lines };
        match op {
            Operator::Yank => {
                let caret = if !lines {
                    range.start
                } else if range.start < motion::line_start(text, from) {
                    motion::first_non_blank(text, range.start)
                } else {
                    from
                };
                self.cursor(text, caret)
            }
            Operator::Delete => {
                let range = if lines { with_line_break(text, range) } else { range };
                let after = splice(text, &range, "");
                let caret = if lines {
                    motion::first_non_blank(&after, range.start.min(after.len()))
                } else {
                    range.start
                };
                self.edit(text, range, String::new(), caret)
            }
            Operator::Change => {
                // `cc` keeps the first line's indent.
                let range = if lines {
                    motion::first_non_blank(text, range.start)..motion::line_end(text, motion::prev(text, range.end))
                } else {
                    range
                };
                self.mode = Mode::Insert;
                let caret = range.start;
                self.edit(text, range, String::new(), caret)
            }
        }
    }

    fn other(&mut self, text: &str, c: char, n: usize) -> Step {
        use self::motion as m;
        let at = self.head;
        match (self.mode, c) {
            (Mode::Normal, 'x') => self.run(text, Some(n), Action::Operate(Operator::Delete, Some(Motion::Right))),
            (Mode::Normal, 'p' | 'P') => self.paste(text, c == 'p', n),
            (Mode::Normal, 'u') => self.command(Command::Undo),
            (Mode::Normal, '/') => self.command(Command::Search),
            (Mode::Normal, 'i' | 'a' | 'I' | 'A') => {
                let caret = match c {
                    'i' => at,
                    'a' => m::through(text, at),
                    'I' => m::first_non_blank(text, at),
                    _ => m::line_end(text, at),
                };
                self.mode = Mode::Insert;
                self.cursor(text, caret)
            }
            (Mode::Normal, 'o' | 'O') => {
                let (indent, eol) = (m::indent(text, at), m::eol(text));
                let (pos, with, caret) = if c == 'o' {
                    let end = m::line_end(text, at);
                    (end, format!("{eol}{indent}"), end + eol.len() + indent.len())
                } else {
                    let start = m::line_start(text, at);
                    (start, format!("{indent}{eol}"), start + indent.len())
                };
                self.mode = Mode::Insert;
                self.edit(text, pos..pos, with, caret)
            }
            (Mode::Normal, 'v' | 'V') => {
                self.mode = if c == 'v' { Mode::Visual } else { Mode::VisualLine };
                self.anchor = at;
                self.show_visual(text)
            }
            (Mode::Visual | Mode::VisualLine, 'v' | 'V') => {
                let mode = if c == 'v' { Mode::Visual } else { Mode::VisualLine };
                if self.mode == mode {
                    self.mode = Mode::Normal;
                    self.cursor(text, at)
                } else {
                    self.mode = mode;
                    self.show_visual(text)
                }
            }
            _ => Step::default(),
        }
    }

    /// `p` (after the cursor, or below its line) and `P` (before, or above), `n` times.
    fn paste(&mut self, text: &str, after: bool, n: usize) -> Step {
        use self::motion as m;
        if self.register.text.is_empty() {
            return Step::default();
        }
        let what = self
            .register
            .text
            .repeat(n.min(MAX_PASTE / self.register.text.len()).max(1));
        let at = self.head;
        if !self.register.lines {
            let pos = if after { m::through(text, at) } else { at };
            let caret = pos + what.len() - what.chars().next_back().map_or(0, char::len_utf8);
            return self.edit(text, pos..pos, what, caret);
        }
        let (pos, with, line) = if !after {
            let start = m::line_start(text, at);
            (start, what, start)
        } else {
            let pos = m::next_line(text, at);
            if pos == text.len() && !text.ends_with('\n') {
                // The last line has no line break: the pasted lines bring one before them instead.
                let eol = m::eol(text);
                let body = what.strip_suffix('\n').unwrap_or(&what);
                let body = body.strip_suffix('\r').unwrap_or(body);
                (pos, format!("{eol}{body}"), pos + eol.len())
            } else {
                (pos, what, pos)
            }
        };
        let caret = m::first_non_blank(&splice(text, &(pos..pos), &with), line);
        self.edit(text, pos..pos, with, caret)
    }

    fn command(&mut self, command: Command) -> Step {
        // The editor moves the caret: the next key takes it as it finds it.
        self.shown = None;
        Step {
            command: Some(command),
            ..Step::default()
        }
    }

    /// Replace `range` with `with`, then put the caret at `caret` in the text after.
    fn edit(&mut self, text: &str, range: Range<usize>, with: String, caret: usize) -> Step {
        let after = splice(text, &range, &with);
        let mut step = self.cursor(&after, caret);
        step.edit = (!range.is_empty() || !with.is_empty()).then_some((range, with));
        step
    }

    /// Put the caret at `at`, on a character in Normal mode.
    fn cursor(&mut self, text: &str, at: usize) -> Step {
        let at = if self.mode == Mode::Normal {
            motion::normal(text, at)
        } else {
            at
        };
        self.head = at;
        self.select(at..at, false)
    }

    fn select(&mut self, range: Range<usize>, reversed: bool) -> Step {
        self.shown = Some((range.clone(), reversed));
        Step {
            select: Some((range, reversed)),
            ..Step::default()
        }
    }

    /// Visual mode's selection, and whether it is whole lines.
    fn visual_range(&self, text: &str) -> (Range<usize>, bool) {
        let (low, high) = (self.anchor.min(self.head), self.anchor.max(self.head));
        if self.mode == Mode::VisualLine {
            (motion::line_start(text, low)..motion::next_line(text, high), true)
        } else {
            (low..motion::next_unit(text, high).min(text.len()), false)
        }
    }

    fn show_visual(&mut self, text: &str) -> Step {
        let (range, _) = self.visual_range(text);
        self.select(range, self.head < self.anchor)
    }
}

/// Read the keys typed so far as one command: a count, then a motion, an operator and its motion, or another key.
/// In Visual mode an operator takes the selection.
fn parse(keys: &str, visual: bool) -> Parse<(Option<usize>, Action)> {
    let mut rest = keys.chars().peekable();
    let first = count(&mut rest);
    let Some(c) = rest.next() else {
        return Parse::Need;
    };
    let operator = match c {
        'd' => Some(Operator::Delete),
        'c' => Some(Operator::Change),
        'y' => Some(Operator::Yank),
        'x' if visual => Some(Operator::Delete),
        _ => None,
    };
    if let Some(op) = operator {
        if visual {
            return Parse::Done((first, Action::Operate(op, None)));
        }
        let second = count(&mut rest);
        let count =
            (first.is_some() || second.is_some()).then(|| (first.unwrap_or(1) * second.unwrap_or(1)).min(MAX_COUNT));
        return match rest.next() {
            None => Parse::Need,
            Some(m) if m == c => Parse::Done((count, Action::Operate(op, None))),
            Some(m) => match motion(m, &mut rest) {
                Parse::Need => Parse::Need,
                Parse::Bad => Parse::Bad,
                Parse::Done(motion) => Parse::Done((count, Action::Operate(op, Some(motion)))),
            },
        };
    }
    if "xpPuiaIAoOvV/".contains(c) {
        return Parse::Done((first, Action::Other(c)));
    }
    match motion(c, &mut rest) {
        Parse::Need => Parse::Need,
        Parse::Bad => Parse::Bad,
        Parse::Done(motion) => Parse::Done((first, Action::Move(motion))),
    }
}

/// A count: digits that do not start with 0, since a lone `0` is a motion.
fn count(rest: &mut Peekable<Chars>) -> Option<usize> {
    let mut count = None;
    while let Some(digit) = rest.peek().and_then(|c| c.to_digit(10)) {
        if count.is_none() && digit == 0 {
            break;
        }
        count = Some((count.unwrap_or(0) * 10 + digit as usize).min(MAX_COUNT));
        rest.next();
    }
    count
}

fn motion(c: char, rest: &mut Peekable<Chars>) -> Parse<Motion> {
    Parse::Done(match c {
        'h' => Motion::Left,
        'l' => Motion::Right,
        'j' => Motion::Down,
        'k' => Motion::Up,
        'w' | 'W' => Motion::WordStart(c == 'W'),
        'e' | 'E' => Motion::WordEnd(c == 'E'),
        'b' | 'B' => Motion::WordBack(c == 'B'),
        '0' => Motion::LineStart,
        '^' => Motion::FirstNonBlank,
        '$' => Motion::LineEnd,
        'G' => Motion::LastLine,
        ';' | ',' => Motion::Again(c == ','),
        '%' => Motion::Bracket,
        'g' => match rest.next() {
            None => return Parse::Need,
            Some('g') => Motion::FirstLine,
            Some(_) => return Parse::Bad,
        },
        'f' | 'F' | 't' | 'T' => match rest.next() {
            None => return Parse::Need,
            Some(ch) => Motion::Find(Find {
                back: c.is_ascii_uppercase(),
                till: c.eq_ignore_ascii_case(&'t'),
                ch,
            }),
        },
        _ => return Parse::Bad,
    })
}

fn find_span(find: Find) -> Span {
    if find.back { Span::Exclusive } else { Span::Inclusive }
}

/// The bytes an operator takes between `from` and `to`, and whether they are whole lines.
fn span(text: &str, from: usize, to: usize, kind: Span) -> (Range<usize>, bool) {
    let (low, high) = (from.min(to), from.max(to));
    match kind {
        Span::Exclusive => (low..high, false),
        Span::Inclusive => (low..motion::through(text, high), false),
        Span::Lines => (motion::line_start(text, low)..motion::next_line(text, high), true),
    }
}

/// `n` whole lines from the cursor's (`dd`, `3yy`).
fn lines(text: &str, from: usize, n: usize) -> (Range<usize>, bool) {
    let last = (motion::line_of(text, from) + n - 1).min(motion::last_line(text));
    (
        motion::line_start(text, from)..motion::next_line(text, motion::nth_line(text, last)),
        true,
    )
}

/// Whole lines to delete: on the last line, which has no line break after it, take the one before it.
fn with_line_break(text: &str, range: Range<usize>) -> Range<usize> {
    if range.end < text.len() || text[range.clone()].ends_with('\n') || range.start == 0 {
        return range;
    }
    let start = range.start - 1;
    let start = if text[..start].ends_with('\r') {
        start - 1
    } else {
        start
    };
    start..range.end
}

fn splice(text: &str, range: &Range<usize>, with: &str) -> String {
    // ponytail: copies the text per edit; fine under the viewer's 1 MB limit, a rope edit if files grow past it.
    [&text[..range.start], with, &text[range.end..]].concat()
}
