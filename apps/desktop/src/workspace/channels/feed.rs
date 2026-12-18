//! A snapshot and its live continuation travel together. Replacing the task on
//! navigation drops its receiver, preventing a late read from changing another channel.
use super::Destination;
use futures::StreamExt;
use nexus_board_client::{Board, Channel, DirectMessage, Error, Message, Result, SlackChannels, ThreadSummary};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct Directory {
    pub channels: Vec<Channel>,
    pub rooms: Option<BTreeMap<String, DirectMessage>>,
    pub slack: Option<SlackChannels>,
    pub emoji: BTreeMap<String, String>,
}

impl Directory {
    pub fn include(&mut self, room: DirectMessage) {
        if !self.channels.iter().any(|c| c.path == room.path) {
            self.channels.push(Channel {
                path: room.path.clone(),
                threads: None,
                messages: None,
            });
        }
        self.rooms
            .get_or_insert_with(BTreeMap::new)
            .insert(room.path.clone(), room);
    }

    pub fn room(&self, path: &str) -> Option<&DirectMessage> {
        self.rooms.as_ref()?.get(path)
    }

    pub fn name<'a>(&'a self, path: &'a str) -> &'a str {
        self.slack
            .as_ref()
            .and_then(|s| s.channels.iter().find(|c| c.path == path))
            .map_or(path, |c| &c.name)
    }
}

pub(super) enum Load {
    Directory(Destination),
    Messages(Destination),
}

pub(super) enum Update {
    Directory(Directory, Destination),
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

fn choose(channels: &[Channel], preferred: Destination) -> Destination {
    if channels.iter().any(|c| Some(&c.path) == preferred.path.as_ref()) {
        preferred
    } else {
        Destination {
            path: channels.first().map(|c| c.path.clone()),
            root: None,
        }
    }
}

async fn watch(board: Board, load: Load, tx: &Sender<Update>) -> Result<()> {
    let Destination { path, root } = match load {
        Load::Directory(preferred) => {
            let (channels, rooms) = tokio::join!(directory(&board), board.direct_messages());
            let mut list = Directory {
                channels: channels?,
                ..Default::default()
            };
            // Only the private directory establishes a DM's audience. A public path can have any name.
            list.channels.retain(|c| !c.path.starts_with("dm/"));
            match rooms {
                Ok(rooms) => {
                    list.rooms = Some(BTreeMap::new());
                    for room in rooms {
                        list.include(room);
                    }
                }
                Err(Error::NotFound(_)) => {} // A board without the private conversation extension.
                Err(error) => return Err(error),
            }
            let selected = choose(&list.channels, preferred);
            if tx.send(Update::Directory(list, selected.clone())).await.is_err() {
                return Ok(());
            }
            selected
        }
        Load::Messages(current) => current,
    };
    let Some(path) = path else { return Ok(()) };
    let page = board.threads(&path, None, Some(50)).await?;
    let mut feed = Box::pin(board.events(Some(&path), Some(page.cursor.clone())));
    let mut roots = page.threads;
    loop {
        // Board's thread page is ordered by its latest activity. In a channel
        // the original post stays put when someone replies, edits or reacts.
        // Numeric IDs break ties when two posts have the same timestamp.
        roots.sort_by(|left, right| {
            let (a, b) = (&left.message, &right.message);
            (&a.created_at, a.id.len(), &a.id).cmp(&(&b.created_at, b.id.len(), &b.id))
        });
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

pub(super) async fn run(board: Board, load: Load, tx: Sender<Update>) {
    tokio::select! {
        _ = tx.closed() => {},
        result = watch(board, load, &tx) => {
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
    fn refresh_keeps_the_thread_only_while_its_channel_is_listed() {
        let channels = ["general", "news"].map(|path| Channel {
            path: path.into(),
            messages: None,
            threads: None,
        });
        let thread = Destination {
            path: Some("news".into()),
            root: Some("42".into()),
        };
        assert!(choose(&channels, thread.clone()) == thread);
        let fallback = choose(&channels[..1], thread.clone());
        assert_eq!(fallback.path.as_deref(), Some("general"));
        assert!(fallback.root.is_none());
        assert!(choose(&[], thread) == Destination::default());
    }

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
