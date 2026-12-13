//! A row of links at the top of each answer in a Code session, as the Nexus app's
//! (`answer-links.tsx`): under the person's message, the pages the turn published (open in the Artifacts tab,
//! as a page card does), up to three files it wrote with lines added and removed (open the turn in Changes, at the
//! file), the media it saved under `.nexus/artifacts/` (an image opens full size, a video in the system's player),
//! then "+N files" (open the turn in Changes). No row when the turn made nothing.
//!
//! Pages are the transcript's [`Block::Page`]s; media are the answer's Markdown links. Files come from the turn's
//! checkpoint (`nexus_workbench::turn_files`), read from git here or through the server's `wb_turn_files`, so they show
//! once the turn has ended. A server's session shows no media chips: its files are not on this computer.

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::changes_source::ChangesSource;
use nexus_workbench::turn_files::TurnFile;

use super::slash::Glyph;
use super::{View, Workspace};
use crate::code::Block;
use crate::file_icons::FileIcon;
use crate::palette::Palette;

pub(super) use nexus_desktop_sessions::answer_links::{Chip, answer_of, chips, is_video, media_in, media_kind, row_of};

/// The turns' files read so far, by turn; None while one is being read.
#[derive(Default)]
pub(super) struct AnswerFiles(HashMap<i64, Option<Vec<TurnFile>>>);

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Workspace {
    /// Read the files of the open Code session's ended turns not read yet, off the UI thread. Called after each read.
    pub(super) fn load_answer_files(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        if !view.loaded || view.is_draft() {
            return;
        }
        let turns: Vec<i64> = view
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Turn { seq, .. } if !view.answer_files.0.contains_key(seq) => Some(*seq),
                _ => None,
            })
            .collect();
        if turns.is_empty() {
            return;
        }
        let thread = view.id.clone();
        let machines = crate::machines::get();
        let machine = machines.machine_of(&thread);
        let folder = match (&machine, &self.code) {
            (None, Some(code)) => code.folder(&thread).ok().map(|folder| folder.path),
            _ => None,
        };
        if machine.is_none() && folder.is_none() {
            return;
        }
        for turn in &turns {
            view.answer_files.0.insert(*turn, None);
        }
        let read = cx.background_executor().spawn({
            let thread = thread.clone();
            async move {
                let mut read = Vec::with_capacity(turns.len());
                for turn in turns {
                    // No checkpoint (a folder outside git, a turn before checkpoints): no files, and nothing to say.
                    let files = match (&machine, &folder) {
                        (Some(machine), _) => {
                            let args = serde_json::json!({ "threadId": thread, "turn": turn });
                            match machines.call(machine, "wb_turn_files", args).await {
                                Ok(Ok(answer)) => serde_json::from_value(answer).unwrap_or_default(),
                                _ => Vec::new(),
                            }
                        }
                        (None, Some(dir)) => {
                            nexus_workbench::turn_files::turn_files(dir, &thread, turn).unwrap_or_default()
                        }
                        (None, None) => Vec::new(),
                    };
                    read.push((turn, files));
                }
                read
            }
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let View::Code(view) = &mut this.view else {
                    return;
                };
                if view.id != thread {
                    return;
                }
                for (turn, files) in read {
                    // The message the turn answers shows them: its item is measured again.
                    let ended = view
                        .blocks
                        .iter()
                        .position(|block| matches!(block, Block::Turn { seq, .. } if *seq == turn));
                    if let Some(ix) = ended.map(|ix| row_of(&view.blocks, ix))
                        && matches!(view.blocks.get(ix), Some(Block::User { .. }))
                        && !files.is_empty()
                    {
                        view.list.remeasure_items(ix..ix + 1);
                    }
                    view.answer_files.0.insert(turn, Some(files));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The row of links under the message at block `ix` of the open Code session; None when its answer made nothing.
    pub(super) fn render_answer_links(
        &self,
        ix: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let View::Code(view) = &self.view else {
            return None;
        };
        if !matches!(view.blocks.get(ix), Some(Block::User { .. })) {
            return None;
        }
        let mut answer = answer_of(&view.blocks, ix);
        if !self.code_media_openable() {
            answer.media.clear();
        }
        let files = answer
            .turn
            .and_then(|turn| view.answer_files.0.get(&turn).cloned().flatten())
            .unwrap_or_default();
        let chips = chips(&answer, &files);
        if chips.is_empty() {
            return None;
        }
        let turn = answer.turn;
        let mut drawn = Vec::with_capacity(chips.len());
        for (n, chip) in chips.into_iter().enumerate() {
            drawn.push(
                self.render_answer_chip(ix, n, chip, turn, palette, cx)
                    .into_any_element(),
            );
        }
        let row = h_flex().flex_wrap().gap(px(6.)).pt(px(10.)).children(drawn);
        Some(row.into_any_element())
    }

    fn render_answer_chip(
        &self,
        ix: usize,
        n: usize,
        chip: Chip,
        turn: Option<i64>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (icon, label, counts): (Option<Glyph>, _, _) = match &chip {
            Chip::Page { title, .. } => (
                Some(Lucide::AppWindow.into()),
                title.clone().unwrap_or_else(|| "Nexus page".into()),
                None,
            ),
            Chip::File(file) => (
                Some(Glyph::File(FileIcon::file(&file.path))),
                file_name(&file.path).to_string(),
                Some((file.added, file.removed)),
            ),
            Chip::Media(path) => (
                Some(
                    if media_kind(path) == Some(true) {
                        Lucide::Film
                    } else {
                        Lucide::Image
                    }
                    .into(),
                ),
                file_name(path).to_string(),
                None,
            ),
            Chip::More(count) => (
                None,
                format!("+{count} {}", if *count == 1 { "file" } else { "files" }),
                None,
            ),
        };
        let tip: SharedString = match &chip {
            Chip::Page { .. } => "Open the page beside the conversation".into(),
            Chip::File(file) => format!("{}: open in Changes", file.path).into(),
            Chip::Media(path) => path.clone().into(),
            Chip::More(_) => "Open this turn in Changes".into(),
        };
        let more = matches!(chip, Chip::More(_));
        div()
            .id(SharedString::from(format!("answer-chip-{ix}-{n}")))
            .h(px(26.))
            .max_w(px(260.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(13.))
            .border_1()
            .border_color(palette.border)
            .bg(palette.raised)
            .text_size(px(12.))
            .text_color(if more { palette.muted } else { palette.foreground })
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .when_some(icon, |chip, icon| {
                chip.child(match icon {
                    Glyph::Icon(icon) => Icon::new(icon)
                        .size(px(13.))
                        .text_color(palette.muted)
                        .into_any_element(),
                    Glyph::File(icon) => img(icon.asset(palette.dark))
                        .flex_none()
                        .size(px(13.))
                        .into_any_element(),
                    // Answer chips name files and links only.
                    Glyph::None | Glyph::Status(_) => div().into_any_element(),
                })
            })
            .child(div().min_w(px(0.)).truncate().child(label))
            .when_some(counts, |chip, (added, removed)| {
                chip.when(added > 0, |chip| {
                    chip.child(div().text_color(gpui_kit::rgb(0x3a8f3e)).child(format!("+{added}")))
                })
                .when(removed > 0, |chip| {
                    chip.child(div().text_color(palette.destructive).child(format!("−{removed}")))
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| this.open_answer_chip(&chip, turn, window, cx)))
    }

    fn open_answer_chip(&mut self, chip: &Chip, turn: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        match chip {
            Chip::Page { page_id, .. } => self.open_code_page(page_id, false, cx),
            Chip::File(file) => {
                if let Some(turn) = turn {
                    self.focus_changes(ChangesSource::Turn(turn), Some(file.path.clone()), window, cx);
                }
            }
            Chip::More(_) => {
                if let Some(turn) = turn {
                    self.focus_changes(ChangesSource::Turn(turn), None, window, cx);
                }
            }
            Chip::Media(path) => self.open_answer_media(path, window, cx),
        }
    }

    /// Whether the open Code session's media can open here: a server's are not on this computer.
    pub(super) fn code_media_openable(&self) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        crate::machines::get().machine_of(&view.id).is_none()
    }
}
