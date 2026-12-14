//! A snapshot and its live continuation travel together. Replacing the task on
//! navigation drops its receiver, preventing a late read from changing another channel.
use futures::StreamExt;
use nexus_board_client::{Board, Channel, Error, Message, Result, SlackChannels, ThreadSummary};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct Directory {
    pub channels: Vec<Channel>,
    pub slack: Option<SlackChannels>,
    pub emoji: BTreeMap<String, String>,
}

impl Directory {
    pub fn name<'a>(&'a self, path: &'a str) -> &'a str {
        self.slack
            .as_ref()
            .and_then(|s| s.channels.iter().find(|c| c.path == path))
            .map_or(path, |c| &c.name)
    }
}

pub(super) enum Update {
    Directory(Directory),
    Snapshot(Vec<ThreadSummary>, Vec<Message>),
    Failed(Error),
}

async fn directory(board: &Board) -> Result<Vec<Channel>> {
    let mut channels = vec![];
    let mut next = None;
    loop {
        let page = board.channels(None, next.as_deref()).await?;
        channels.extend(page.channels);
        next = page.next;
        if next.is_none() {
            return Ok(channels);
        }
    }
}

async fn watch(board: Board, mut path: Option<String>, root: Option<String>, tx: &Sender<Update>) -> Result<()> {
    if path.is_none() {
        let channels = directory(&board).await?;
        path = channels.first().map(|c| c.path.clone());
        if tx
            .send(Update::Directory(Directory {
                channels,
                ..Default::default()
            }))
            .await
            .is_err()
        {
            return Ok(());
        }
    }
    let Some(path) = path else { return Ok(()) };
    let page = board.threads(&path, None, Some(50)).await?;
    let mut feed = Box::pin(board.events(Some(&path), Some(page.cursor.clone())));
    let mut roots = page.threads;
    loop {
        let thread = if let Some(id) = root.as_ref() {
            let t = board.thread(id, None, Some(100)).await?;
            std::iter::once(t.message).chain(t.replies).collect()
        } else {
            Vec::new()
        };
        if tx.send(Update::Snapshot(roots, thread)).await.is_err() {
            return Ok(());
        }
        loop {
            match feed.next().await {
                Some(Ok(_)) => break,
                Some(Err(error)) => {
                    if tx.send(Update::Failed(error)).await.is_err() {
                        return Ok(());
                    }
                }
                None => return Ok(()),
            }
        }
        // Collapse a burst of edits and reactions into a single refresh.
        let delay = tokio::time::sleep(Duration::from_millis(100));
        tokio::pin!(delay);
        loop {
            tokio::select! {
                _ = &mut delay => break,
                item = feed.next() => match item {
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        if tx.send(Update::Failed(error)).await.is_err() {
                            return Ok(());
                        }
                        break;
                    }
                    None => return Ok(()),
                },
            }
        }
        roots = board.threads(&path, None, Some(50)).await?.threads;
    }
}

pub(super) async fn run(board: Board, path: Option<String>, root: Option<String>, tx: Sender<Update>) {
    tokio::select! {
        _ = tx.closed() => {},
        result = watch(board, path, root, &tx) => {
            if let Err(error) = result {
                drop(tx.send(Update::Failed(error)).await);
            }
        }
    }
}

/// Resolve a custom emoji without following arbitrary remote URLs or unbounded aliases.
pub(super) fn emoji_image<'a>(emoji: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let mut value = emoji.get(name)?;
    for _ in 0..8 {
        if let Some(alias) = value.strip_prefix("alias:") {
            value = emoji.get(alias)?;
        } else {
            return value.starts_with("https://emoji.slack-edge.com/").then_some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolve_aliases_only_to_slack_images() {
        let emoji = BTreeMap::from([
            ("one".into(), "https://emoji.slack-edge.com/T/one.png".into()),
            ("two".into(), "alias:one".into()),
            ("loop".into(), "alias:loop".into()),
            ("external".into(), "https://example.org/a.png".into()),
        ]);
        assert_eq!(
            emoji_image(&emoji, "two"),
            Some("https://emoji.slack-edge.com/T/one.png")
        );
        assert_eq!(emoji_image(&emoji, "loop"), None);
        assert_eq!(emoji_image(&emoji, "external"), None);
    }
}
