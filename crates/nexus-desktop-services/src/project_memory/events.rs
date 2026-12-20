//! Gateway's wake signal for a project's memory: a server-sent event stream whose `ready`, `changed` and `resync`
//! events each mean "pull now". It carries no note text, and it is a hint only.

use futures::StreamExt;
use nexus_client::project_memory::events;
use nexus_client::{Client, Method};

/// Counts the events in a server-sent stream. Keep-alive comments (`:` lines) are not events.
#[derive(Default)]
pub struct Wakes {
    buffer: Vec<u8>,
}

impl Wakes {
    /// Add bytes; answers how many complete events they finished.
    pub fn push(&mut self, bytes: &[u8]) -> usize {
        self.buffer.extend(bytes.iter().filter(|byte| **byte != b'\r'));
        let mut events = 0;
        while let Some(at) = self.buffer.windows(2).position(|pair| pair == b"\n\n") {
            let block: Vec<u8> = self.buffer.drain(..at + 2).collect();
            let event = block
                .split(|byte| *byte == b'\n')
                .any(|line| !line.is_empty() && !line.starts_with(b":"));
            events += usize::from(event);
        }
        events
    }
}

/// How a watch ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// Gateway refused the stream with this status: the next pass says why.
    Refused(u16),
    /// The stream closed or failed: reconnect, and pull.
    Closed,
}

/// Watch project `project`'s wake signal, calling `wake` for each event, until the stream ends.
pub async fn watch(client: Client, project: String, wake: impl Fn()) -> Ended {
    let accept = [("accept".to_owned(), "text/event-stream".to_owned())];
    let Ok((status, _, stream)) = client.stream(Method::GET, &events(&project), &accept, None).await else {
        return Ended::Closed;
    };
    if status != 200 {
        return Ended::Refused(status);
    }
    let mut stream = std::pin::pin!(stream);
    let mut wakes = Wakes::default();
    while let Some(Ok(chunk)) = stream.next().await {
        for _ in 0..wakes.push(&chunk) {
            wake();
        }
    }
    Ended::Closed
}

#[cfg(test)]
mod tests {
    use super::Wakes;

    #[test]
    fn each_event_wakes_once_and_keep_alives_never() {
        let mut wakes = Wakes::default();
        assert_eq!(wakes.push(b": keep-alive\n\n"), 0);
        assert_eq!(wakes.push(b"event: ready\n\nevent: chan"), 1);
        assert_eq!(wakes.push(b"ged\r\ndata: {\"projectId\":\"prj_1\"}\r\n\r\n"), 1);
    }
}
