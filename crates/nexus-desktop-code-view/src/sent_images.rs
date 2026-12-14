//! The open Code session's sent images: each message keeps its image handles across redraws and transcript reads, so
//! GPUI draws them without loading them again.

use std::sync::Arc;

use nexus_desktop_sessions::code_media::{self, ToolImage};

/// Each message keeps its image handles across redraws and transcript refreshes.
#[derive(Default)]
pub struct SentImages(std::collections::HashMap<i64, Arc<Vec<ToolImage>>>);

impl SentImages {
    /// Keep message `seq`'s handles, made when it was sent.
    pub fn keep(&mut self, seq: i64, images: Arc<Vec<ToolImage>>) {
        self.0.insert(seq, images);
    }

    /// Message `seq`'s image handles, made from `images` the first time it draws.
    pub fn get(&mut self, seq: i64, images: &[nexus_workbench::event::Image]) -> Arc<Vec<ToolImage>> {
        self.0
            .entry(seq)
            .or_insert_with(|| Arc::new(code_media::tool_images(images.to_vec())))
            .clone()
    }
}
