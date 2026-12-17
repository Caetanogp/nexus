//! A server's shell between New shell and its start. The machine may first wake and connect, so its row and its screen
//! show at once and take the typing, which goes to the shell in order once it runs (`input.rs`).
use super::*;

impl SharedTerminals {
    /// Show the row of the shell that New shell starts, open and focused. Here a shell starts at once: only a server's
    /// pane does this.
    pub(super) fn show_opening(&mut self, cx: &mut Context<Self>) {
        if self.echo.is_none() || self.busy || self.read_only || !self.is_current() {
            return;
        }
        let id = format!("opening-{}", uuid::Uuid::new_v4());
        let entry = Entry {
            id: id.clone(),
            name: "Interactive shell".into(),
            interactive: true,
            command: "Interactive shell".into(),
            reason: None,
            cwd: String::new(),
            status: "starting".into(),
            created_at: view::now_ms(),
            private: false,
            owner: "user".into(),
            closed: false,
            exit_code: None,
            deleted: false,
            route: workbench_route(),
            restored: false,
            input_count: 0,
            stop_requested: false,
            waits: true,
            bypass_code: None,
            bypass_reason: None,
        };
        self.inputs
            .borrow_mut()
            .insert(id.clone(), Rc::new(std::cell::RefCell::new(input::Queue::held())));
        let send = self.output_sender(id.clone(), cx);
        let view = cx.new(|cx| {
            let mut view = Terminal::attached(send, cx);
            view.feed(&[], true, false, cx);
            view
        });
        self.outputs.insert(id.clone(), Output { view, cursor: 0 });
        self.entries.push(entry.clone());
        self.opening = Some(entry);
        self.inline_selected = Some(id.clone());
        self.inline_open = true;
        self.selected = Some(id.clone());
        self.focus_output = Some(id);
        self.expanded = true;
        cx.notify();
    }

    pub(super) fn is_opening(&self, id: &str) -> bool {
        self.opening.as_ref().is_some_and(|opening| opening.id == id)
    }

    /// The host's list with the row of the shell that starts. The host lists that shell too, from before its answer
    /// comes back: a new shell of the person's waits for the answer, so it does not show twice.
    pub(super) fn with_opening(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        if let Some(opening) = &self.opening {
            entries.retain(|entry| {
                !entry.interactive || entry.owner != "user" || self.entries.iter().any(|known| known.id == entry.id)
            });
            entries.push(opening.clone());
        }
        entries
    }

    /// The shell runs as `entry`: its row and its screen become that command's, and what was typed goes to it. What
    /// the person looks at and where they type stay as they are.
    pub(super) fn adopt_opening(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let id = entry.id.clone();
        let rename = |chosen: &mut Option<String>| {
            if chosen.as_ref() == Some(&opening.id) {
                *chosen = Some(id.clone());
            }
        };
        rename(&mut self.inline_selected);
        rename(&mut self.selected);
        rename(&mut self.focus_output);
        if self.collapsed.remove(&opening.id) {
            self.collapsed.insert(id.clone());
        }
        // It is the same row: it does not arrive again.
        if let Some(seen) = &mut self.seen {
            seen.insert(id.clone());
        }
        self.entries.retain(|known| known.id != opening.id && known.id != id);
        self.entries.push(entry);
        let queue = self.inputs.borrow_mut().remove(&opening.id);
        if let Some(queue) = queue {
            self.inputs.borrow_mut().insert(id.clone(), queue);
        }
        if let Some(output) = self.outputs.remove(&opening.id) {
            let send = self.output_sender(id.clone(), cx);
            output.view.update(cx, |view, _| view.send_through(send));
            self.outputs.insert(id.clone(), output);
        }
        self.writer(id, cx).release();
        cx.notify();
    }

    /// The shell did not start: its row goes, with what was typed for it. The pane's error says why.
    pub(super) fn drop_opening(&mut self) {
        if let Some(opening) = self.opening.take() {
            self.entries.retain(|entry| entry.id != opening.id);
            self.outputs.remove(&opening.id);
            self.inputs.borrow_mut().remove(&opening.id);
            self.collapsed.remove(&opening.id);
        }
    }
}
