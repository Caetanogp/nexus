//! What the answer to a person's message in a Code session made, read from the transcript: the pages it published,
//! the media it saved under `.nexus/artifacts/` and the turn it ended in. The app draws these as the row of links at
//! the top of each answer (`workspace::answer_links`), with the files the turn wrote.

use std::sync::LazyLock;

use nexus_workbench::turn_files::TurnFile;

use crate::code::Block;
/// The files the row names one by one; the rest are "+N files".
const SHOWN_FILES: usize = 3;

/// Where an agent saves screenshots and videos (`nexus_workbench::output_media::ARTIFACTS_DIR`).
const ARTIFACTS: &str = ".nexus/artifacts/";

/// A Markdown link's or image's destination.
static LINK: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"!?\[[^\]\n]*\]\(\s*<?([^)\s>]+)>?").expect("a valid pattern"));

/// What the answer to a message made, read from the blocks up to the next message.
#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    /// The turn's `turnEnd` event, once it ended: its files can be read.
    pub turn: Option<i64>,
    /// The pages, as (id, title).
    pub pages: Vec<(String, Option<String>)>,
    /// The media paths, as the answer wrote them.
    pub media: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Chip {
    Page { page_id: String, title: Option<String> },
    File(TurnFile),
    Media(String),
    More(usize),
}

/// The answer to the message at block `ix`: the pages, media and turn end in the blocks after it.
pub fn answer_of(blocks: &[Block], ix: usize) -> Answer {
    let mut answer = Answer::default();
    for block in blocks.iter().skip(ix + 1) {
        match block {
            Block::User { .. } => break,
            Block::Turn { seq, .. } => {
                answer.turn = Some(*seq);
                break;
            }
            Block::Page { page_id, title, .. } => match answer.pages.iter_mut().find(|(id, _)| id == page_id) {
                Some((_, known)) if known.is_none() => known.clone_from(title),
                Some(_) => {}
                None => answer.pages.push((page_id.clone(), title.clone())),
            },
            Block::Text(text) => {
                for path in media_in(text) {
                    if !answer.media.contains(&path) {
                        answer.media.push(path);
                    }
                }
            }
            _ => {}
        }
    }
    answer
}

/// The row's chips, in order: pages, up to three files, media, then "+N files". Empty: no row.
pub fn chips(answer: &Answer, files: &[TurnFile]) -> Vec<Chip> {
    let pages = answer.pages.iter().map(|(page_id, title)| Chip::Page {
        page_id: page_id.clone(),
        title: title.clone(),
    });
    let shown = files.iter().take(SHOWN_FILES).cloned().map(Chip::File);
    let media = answer.media.iter().cloned().map(Chip::Media);
    let more = (files.len() > SHOWN_FILES).then(|| Chip::More(files.len() - SHOWN_FILES));
    pages.chain(shown).chain(media).chain(more).collect()
}

/// The images and videos under `.nexus/artifacts/` an answer links to or shows, as the Nexus app's `mediaReference`:
/// local paths (or `file:` URLs) without a line, each once.
pub fn media_in(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for link in LINK.captures_iter(text) {
        let target = &link[1];
        let path = target.strip_prefix("file://").unwrap_or(target);
        let local = !path.contains("://") && !path.contains('#') && !path.contains('?');
        if local && path.contains(ARTIFACTS) && media_kind(path).is_some() && !found.iter().any(|seen| seen == path) {
            found.push(path.to_string());
        }
    }
    found
}

/// Whether a media path is a video, not an image.
pub fn is_video(path: &str) -> bool {
    media_kind(path) == Some(true)
}

/// Whether a path is an image or a video, by its extension (`inline-media-model.ts`'s `mediaKind`).
pub fn media_kind(path: &str) -> Option<bool> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(false),
        "mp4" | "webm" | "mov" => Some(true),
        _ => None,
    }
}

/// The message block a row of links belongs to for block `ix`: the last message at or before it, else `ix`. A block
/// that changes there changes that message's row, so its item is measured again (`CodeView::set`).
pub fn row_of(blocks: &[Block], ix: usize) -> usize {
    blocks
        .iter()
        .take(ix + 1)
        .rposition(|block| matches!(block, Block::User { .. }))
        .unwrap_or(ix)
}

#[cfg(test)]
mod tests {
    use super::{Answer, Block, Chip, TurnFile, answer_of, chips, media_in, row_of};
    use nexus_workbench::event::TurnStatus;
    use nexus_workbench::turn_files::FileStatus;

    fn user(seq: i64) -> Block {
        Block::User {
            seq,
            at: 0,
            text: "Do it".into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn turn(seq: i64) -> Block {
        Block::Turn {
            seq,
            at: 0,
            status: TurnStatus::Completed,
            duration_ms: 1,
            cost_usd: None,
            tokens: 0,
            model: None,
            agent: None,
            reverted: false,
        }
    }

    fn page(id: &str, title: Option<&str>) -> Block {
        Block::Page {
            page_id: id.into(),
            title: title.map(str::to_string),
            turn: 1,
            seq: 2,
            written: true,
        }
    }

    fn file(path: &str) -> TurnFile {
        TurnFile {
            path: path.into(),
            added: 2,
            removed: 1,
            status: FileStatus::Modified,
        }
    }

    fn blocks() -> Vec<Block> {
        vec![
            user(1),
            page("pag_1", Some("Q3 spend")),
            Block::Text(
                "See ![login](.nexus/artifacts/login.png), [flow](./.nexus/artifacts/flow.webm) and \
                 [notes](docs/a.png)."
                    .into(),
            ),
            page("pag_2", None),
            turn(6),
            user(7),
            Block::Text("Working on it.".into()),
        ]
    }

    #[test]
    fn an_answer_holds_its_pages_media_and_turn_up_to_the_next_message() {
        assert_eq!(
            answer_of(&blocks(), 0),
            Answer {
                turn: Some(6),
                pages: vec![("pag_1".into(), Some("Q3 spend".into())), ("pag_2".into(), None)],
                media: vec![
                    ".nexus/artifacts/login.png".into(),
                    "./.nexus/artifacts/flow.webm".into()
                ],
            }
        );
        // A turn still running has no end yet, so no files.
        assert_eq!(answer_of(&blocks(), 5), Answer::default());
    }

    #[test]
    fn the_chips_go_pages_files_media_then_the_rest_of_the_files() {
        let answer = answer_of(&blocks(), 0);
        let files: Vec<TurnFile> = ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"].map(file).into();
        let kinds: Vec<&str> = chips(&answer, &files)
            .iter()
            .map(|chip| match chip {
                Chip::Page { .. } => "page",
                Chip::File(_) => "file",
                Chip::Media(_) => "media",
                Chip::More(_) => "more",
            })
            .collect();
        assert_eq!(
            kinds,
            ["page", "page", "file", "file", "file", "media", "media", "more"]
        );
        assert_eq!(chips(&answer, &files).last(), Some(&Chip::More(2)));
        assert!(
            !chips(&answer, &files[..3])
                .iter()
                .any(|chip| matches!(chip, Chip::More(_)))
        );
    }

    #[test]
    fn an_answer_that_made_nothing_has_no_row() {
        assert!(chips(&answer_of(&blocks(), 5), &[]).is_empty());
    }

    #[test]
    fn media_are_local_images_and_videos_under_the_artifacts_folder() {
        let text = "![a](.nexus/artifacts/a.PNG) ![b](https://x.com/.nexus/artifacts/b.png) \
                    [c](.nexus/artifacts/c.txt) [d](file:///home/me/app/.nexus/artifacts/d.mp4) \
                    [e](.nexus/artifacts/e.png#L3) ![a again](.nexus/artifacts/a.PNG)";
        assert_eq!(
            media_in(text),
            [".nexus/artifacts/a.PNG", "/home/me/app/.nexus/artifacts/d.mp4"]
        );
    }

    #[test]
    fn a_change_in_an_answer_measures_its_message_again() {
        let blocks = blocks();
        assert_eq!(row_of(&blocks, 3), 0);
        assert_eq!(row_of(&blocks, 6), 5);
        assert_eq!(row_of(&blocks[1..], 1), 1);
    }
}
