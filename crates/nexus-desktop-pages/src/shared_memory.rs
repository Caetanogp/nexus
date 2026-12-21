mod bulk;
mod exchange_view;
mod filter;
mod moving;
mod project_notes;
#[cfg(test)]
mod project_notes_tests;
mod projects;
mod selection;
#[cfg(test)]
mod tests;
mod view;

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use filter::{Filter, RepositoryPill};
use gpui_kit::component::input::TextareaState;
use gpui_kit::*;
use nexus_agent_memory::{Counts, Entry, Repository, Scope, Sharing, Source, Store, preview};
use nexus_client::local_agents::native_memory::{self, ExchangeScope};
use nexus_workbench::{accounts, event::SessionAgent};
use projects::{ProjectSharing, ReadProjects};
use selection::{Checkouts, Selection};
use uuid::Uuid;

use super::{DeviceCtx, desktop_app::off_thread, download::downloads_folder};

/// Save through the runner if this app owns the Code sessions' store.
type SaveProjectSharing = Rc<dyn Fn(String, Sharing, &App) -> Option<crate::code_run::Answer<Sharing>>>;

pub fn build(ctx: DeviceCtx, cx: &mut App) -> Option<AnyView> {
    #[cfg(not(any(test, feature = "test-support")))]
    let store = Store::local().map_err(|error| error.to_string());
    #[cfg(any(test, feature = "test-support"))]
    let store = Ok(Store::new(crate::paths::test_root().join("shared-memory")));
    let selection_file =
        crate::paths::app_settings_file().map(|file| file.with_file_name("shared-memory-repository.json"));
    let code = ctx.code.clone();
    let save: SaveProjectSharing =
        Rc::new(move |id, sharing, cx| Some(code(cx).projects?.set_memory_sharing(id, sharing)));
    let read: ReadProjects = Arc::new(projects::read_local);
    Some(build_view_with(store, selection_file, read, Some(save), cx).into())
}

#[cfg(test)]
fn build_view(store: Result<Store, String>, selection_file: Option<PathBuf>, cx: &mut App) -> Entity<SharedMemory> {
    build_view_with(store, selection_file, Arc::new(Vec::new), None, cx)
}

fn build_view_with(
    store: Result<Store, String>,
    selection_file: Option<PathBuf>,
    read_projects: ReadProjects,
    save_project: Option<SaveProjectSharing>,
    cx: &mut App,
) -> Entity<SharedMemory> {
    cx.new(|cx| {
        let mut page = SharedMemory {
            store,
            selection_file,
            read_projects,
            save_project,
            moving: None,
            snapshot: Snapshot::default(),
            filter: Filter::All,
            visible: Vec::new(),
            selected_notes: BTreeSet::new(),
            busy: false,
            checkout_menu_open: false,
            checkout_menu_focus: cx.focus_handle(),
            confirming_off: false,
            confirming_forget: None,
            confirming_note: None,
            entries_scroll: UniformListScrollHandle::new(),
            editor: None,
            notice: None,
            error: None,
            _project_watch: crate::services::config::project_memory_enabled()
                .then(|| SharedMemory::watch_project_memory(cx)),
        };
        page.run(RepositoryRequest::Restore, |_, _| Ok(Update::Finished(None)), cx);
        page
    })
}

enum RepositoryRequest {
    Restore,
    Choose(PathBuf),
    AddDestination(PathBuf),
    PickCheckout(PathBuf),
    Pick(Filter),
    Current,
}

enum Update {
    Finished(Option<String>),
    ConfirmDisable,
    /// Ask about Forget all with counts read just now.
    ConfirmForgetAll,
}

#[derive(Default)]
struct Snapshot {
    enabled: bool,
    selection: Selection,
    checkouts: Checkouts,
    /// Every note on this computer, newest first.
    entries: Vec<MemoryRow>,
    repositories: Vec<RepositoryPill>,
    counts: Counts,
    skipped: usize,
    /// The Code projects on this computer and their Memory choice.
    projects: Vec<ProjectSharing>,
    /// Each synced project's notes and review, whether or not local memory is on.
    project_memory: Vec<project_notes::ProjectNotes>,
}

struct MemoryRow {
    entry: Entry,
    preview: String,
    detail: String,
}

impl Snapshot {
    fn load(
        store: &Store,
        selection: Selection,
        checkouts: Checkouts,
        read_projects: &ReadProjects,
    ) -> io::Result<Self> {
        let enabled = store.enabled()?;
        let notes = if enabled {
            store.all_entries()?
        } else {
            nexus_agent_memory::Entries::default()
        };
        let counts = Counts::of(&notes.entries);
        let repositories = filter::repositories(&notes.entries, checkouts.keys());
        let entries = notes
            .entries
            .into_iter()
            .rev()
            .map(|entry| MemoryRow {
                preview: preview(&entry.text),
                detail: filter::detail(&entry),
                entry,
            })
            .collect();
        Ok(Self {
            enabled,
            selection,
            checkouts,
            entries,
            repositories,
            counts,
            skipped: notes.skipped,
            projects: if enabled { read_projects() } else { Vec::new() },
            project_memory: project_notes::read(),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum ForgetConfirmation {
    Entry(Uuid),
    Selected,
    All,
    /// Every note of a repository whose folder is gone.
    Repository(String),
}

struct SharedMemory {
    store: Result<Store, String>,
    selection_file: Option<PathBuf>,
    read_projects: ReadProjects,
    save_project: Option<SaveProjectSharing>,
    /// The open move or copy panel.
    moving: Option<moving::Moving>,
    snapshot: Snapshot,
    /// The picked pill, and the indexes of the notes it shows.
    filter: Filter,
    visible: Vec<usize>,
    selected_notes: BTreeSet<Uuid>,
    busy: bool,
    checkout_menu_open: bool,
    checkout_menu_focus: FocusHandle,
    confirming_off: bool,
    confirming_forget: Option<ForgetConfirmation>,
    /// The synced project note whose Delete asks, by its project's cache and its id, with the version Delete opened on
    /// (`project_notes.rs`).
    confirming_note: Option<(PathBuf, String, nexus_agent_memory::project::Seen)>,
    entries_scroll: UniformListScrollHandle,
    editor: Option<(Option<Uuid>, Entity<TextareaState>)>,
    notice: Option<String>,
    error: Option<String>,
    /// Reads the synced projects again when one's memory changes state; None while the flag is off.
    _project_watch: Option<Task<()>>,
}

impl SharedMemory {
    /// Show the picked pill's notes. Fall back to All notes if the repository is gone.
    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        let known = match &filter {
            Filter::Repository(key) => self.snapshot.repositories.iter().any(|pill| &pill.key == key),
            Filter::All | Filter::AllProjects => true,
        };
        let filter = if known { filter } else { Filter::All };
        if self.filter != filter {
            self.selected_notes.clear();
            self.moving = None;
        }
        self.filter = filter;
        self.snapshot.selection.filter = self.filter.clone();
        self.visible = (self.snapshot.entries.iter().enumerate())
            .filter(|(_, row)| self.filter.shows(&row.entry.scope))
            .map(|(index, _)| index)
            .collect();
        if !self.selected_notes.is_empty() {
            let visible: BTreeSet<_> = self.visible_note_ids().collect();
            self.selected_notes.retain(|id| visible.contains(id));
        }
        if self.selected_notes.is_empty() && self.moving.as_ref().is_some_and(moving::Moving::is_bulk) {
            self.moving = None;
        }
        self.confirming_forget = None;
        self.checkout_menu_open = false;
        cx.notify();
    }

    fn select_repository(&mut self, checkout: PathBuf, cx: &mut Context<Self>) {
        self.run(
            RepositoryRequest::Choose(checkout),
            |_, _| Ok(Update::Finished(None)),
            cx,
        );
    }

    fn pick_checkout(&mut self, checkout: PathBuf, cx: &mut Context<Self>) {
        self.run(
            RepositoryRequest::PickCheckout(checkout),
            |_, _| Ok(Update::Finished(None)),
            cx,
        );
    }

    fn pick_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.run(RepositoryRequest::Pick(filter), |_, _| Ok(Update::Finished(None)), cx);
    }

    fn operate(
        &mut self,
        action: impl FnOnce(&Store, Option<&Path>) -> io::Result<Option<String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run(
            RepositoryRequest::Current,
            move |store, checkout| action(store, checkout).map(Update::Finished),
            cx,
        );
    }

    fn run(
        &mut self,
        request: RepositoryRequest,
        action: impl FnOnce(&Store, Option<&Path>) -> io::Result<Update> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let store = match &self.store {
            Ok(store) => store.clone(),
            Err(error) => {
                self.error = Some(error.clone());
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.notice = None;
        self.error = None;
        let selection_file = self.selection_file.clone();
        let read_projects = self.read_projects.clone();
        let mut selection = self.snapshot.selection.clone();
        let started = nexus_workbench::project_memory_launch::changes();
        off_thread(
            cx,
            move || {
                let persist = matches!(
                    request,
                    RepositoryRequest::Choose(_)
                        | RepositoryRequest::AddDestination(_)
                        | RepositoryRequest::PickCheckout(_)
                        | RepositoryRequest::Pick(_)
                );
                match request {
                    RepositoryRequest::Restore => {
                        selection = selection_file.as_deref().map(Selection::read).unwrap_or_default();
                    }
                    RepositoryRequest::Choose(folder) => selection.choose_folder(&folder)?,
                    RepositoryRequest::AddDestination(folder) => selection.add_destination(&folder)?,
                    RepositoryRequest::PickCheckout(folder) => selection.pick_checkout(&folder)?,
                    RepositoryRequest::Pick(filter) => selection.filter = filter,
                    RepositoryRequest::Current => {}
                }
                let checkouts = selection.known(selection::local_project_folders());
                let update = action(&store, checkouts.exchange_checkout(&selection))?;
                if persist && let Some(file) = selection_file {
                    selection.write(&file)?;
                }
                let snapshot = Snapshot::load(&store, selection, checkouts, &read_projects);
                Ok::<_, io::Error>((snapshot, update))
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok((snapshot, update)) => {
                        let forget_all = matches!(update, Update::ConfirmForgetAll);
                        let confirm_disable = matches!(update, Update::ConfirmDisable);
                        this.notice = match update {
                            Update::Finished(notice) => notice,
                            Update::ConfirmDisable | Update::ConfirmForgetAll => None,
                        };
                        let mut snapshot = match snapshot {
                            Ok(snapshot) => snapshot,
                            Err(error) => {
                                this.error = Some(error.to_string());
                                return;
                            }
                        };
                        let projects = project_notes::settled(
                            std::mem::take(&mut snapshot.project_memory),
                            started,
                            std::mem::take(&mut this.snapshot.project_memory),
                            nexus_workbench::project_memory_launch::changes(),
                            &nexus_workbench::project_memory_launch::ready(),
                        );
                        this.confirming_off = snapshot.enabled && confirm_disable;
                        let filter = snapshot.selection.filter.clone();
                        this.snapshot = snapshot;
                        this.show_project_memory(projects);
                        this.editor = None;
                        this.set_filter(filter, cx);
                        if forget_all {
                            this.confirming_forget = Some(ForgetConfirmation::All);
                        }
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
            },
        );
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if !self.snapshot.enabled {
            self.set_enabled(true, cx);
            return;
        }
        let show_confirmation = !self.confirming_off;
        self.run(
            RepositoryRequest::Current,
            move |store, _| {
                if store.disable_if_empty()? || !show_confirmation {
                    Ok(Update::Finished(None))
                } else {
                    Ok(Update::ConfirmDisable)
                }
            },
            cx,
        );
    }

    fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.operate(
            move |store, _| {
                store.set_enabled(enabled)?;
                Ok(None)
            },
            cx,
        );
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        self.browse_repository(Self::select_repository, cx);
    }

    fn browse_repository(&mut self, apply: fn(&mut Self, PathBuf, &mut Context<Self>), cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a repository".into()),
        });
        cx.spawn(async move |this, cx| match picked.await {
            Ok(Ok(Some(paths))) => {
                if let Some(folder) = paths.into_iter().next()
                    && let Err(error) = this.update(cx, |view, cx| apply(view, folder, cx))
                {
                    eprintln!("Shared memory page closed: {error}");
                }
            }
            Ok(Err(error)) => {
                if let Err(closed) = this.update(cx, |view, cx| {
                    view.error = Some(error.to_string());
                    cx.notify();
                }) {
                    eprintln!("Shared memory page closed: {closed}");
                }
            }
            _ => {}
        })
        .detach();
    }

    fn exchange(&mut self, agent: SessionAgent, importing: bool, cx: &mut Context<Self>) {
        let selected = self.filter.clone();
        self.operate(
            move |store, checkout| {
                let coding = agent.coding().expect("native memory is for coding agents");
                let home = dirs::home_dir().ok_or_else(|| io::Error::other("Your home folder is unavailable."))?;
                let data =
                    crate::paths::data_dir().ok_or_else(|| io::Error::other("Your app data folder is unavailable."))?;
                let env = |name: &str| std::env::var(name).ok();
                let root = data.join("accounts");
                let scope = match &selected {
                    Filter::All | Filter::AllProjects => ExchangeScope::Shared,
                    Filter::Repository(key) => {
                        let checkout = checkout
                            .filter(|folder| {
                                Repository::discover(folder)
                                    .is_some_and(|repo| repo.scope() == Scope::Repository(key.clone()))
                            })
                            .ok_or_else(|| io::Error::other("Choose a checkout for this repository."))?;
                        ExchangeScope::Checkout(checkout)
                    }
                };
                let count = if importing {
                    let profiles = accounts::memory_profiles(Some(&root), agent, &home, &env);
                    native_memory::import_scoped(store, coding, &profiles, scope)?
                } else {
                    let profile = accounts::profile_dir(agent, &home, &env)
                        .ok_or_else(|| std::io::Error::other("This agent manages its own memory."))?;
                    native_memory::export_scoped(store, coding, &profile, scope)?
                };
                if importing && count == 0 {
                    return Ok(Some("No new notes to import.".into()));
                }
                let verb = if importing { "Imported" } else { "Exported" };
                Ok(Some(format!("{verb} {count} {}.", notes_word(count))))
            },
            cx,
        );
    }

    fn export_markdown(&mut self, turn_off: bool, cx: &mut Context<Self>) {
        let scope = self.filter.new_note_scope();
        let picked = cx.prompt_for_new_path(&downloads_folder(), Some("nexus-shared-memory.md"));
        cx.spawn(async move |this, cx| {
            let apply = match picked.await {
                Ok(Ok(Some(destination))) => this.update(cx, |view, cx| {
                    view.operate(
                        move |store, _| {
                            let count = if turn_off {
                                store.export_all_markdown(&destination)?
                            } else {
                                store.export_scope_markdown(&scope, &destination)?
                            };
                            if turn_off {
                                store.set_enabled(false)?;
                            }
                            Ok(Some(format!("Exported {count} {}.", notes_word(count))))
                        },
                        cx,
                    )
                }),
                Ok(Err(error)) => this.update(cx, |view, cx| {
                    view.error = Some(error.to_string());
                    cx.notify();
                }),
                _ => return,
            };
            if let Err(error) = apply {
                eprintln!("Shared memory page closed: {error}");
            }
        })
        .detach();
    }

    fn edit(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.snapshot.entries.iter().find(|row| row.entry.id == id) else {
            return;
        };
        self.open_editor(Some(id), row.entry.text.clone(), window, cx);
    }

    fn open_editor(&mut self, id: Option<Uuid>, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let editor = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).rows(6);
            input.set_value(text, window, cx);
            input
        });
        editor.update(cx, |input, cx| input.focus(window, cx));
        self.editor = Some((id, editor));
        self.confirming_forget = None;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some((id, editor)) = &self.editor else { return };
        let (id, text) = (*id, editor.read(cx).value().to_string());
        let scope = self.filter.new_note_scope();
        self.operate(
            move |store, _| {
                if let Some(id) = id {
                    entry_result(store.edit_by_id(id, &text)?, "Saved the note.")
                } else {
                    store.remember(scope.clone(), Source::Person, &text)?;
                    Ok(Some(filter::saved_text(&scope)))
                }
            },
            cx,
        );
    }

    /// Read the notes again, then ask about Forget all with what is there now.
    fn ask_forget_all(&mut self, cx: &mut Context<Self>) {
        self.run(RepositoryRequest::Current, |_, _| Ok(Update::ConfirmForgetAll), cx);
    }

    fn forget_all(&mut self, cx: &mut Context<Self>) {
        self.operate(
            |store, _| {
                store.forget_all()?;
                Ok(Some("Forgot all notes.".into()))
            },
            cx,
        );
    }

    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.operate(
            move |store, _| entry_result(store.forget_by_id(id)?, "Forgot the note."),
            cx,
        );
    }

    /// Forget every note of a repository whose folder is gone.
    fn forget_repository(&mut self, key: String, cx: &mut Context<Self>) {
        self.operate(
            move |store, _| {
                let count = store.forget_scope(&Scope::Repository(key))?;
                Ok(Some(format!("Forgot {count} {}.", notes_word(count))))
            },
            cx,
        );
    }

    /// Give a gone repository's notes to the repository of a folder the person picks.
    fn reconnect(&mut self, key: String, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the repository's folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            let apply = this.update(cx, |view, cx| {
                view.operate(
                    move |store, _| {
                        let to = Repository::discover(&folder)
                            .ok_or_else(|| io::Error::other("Choose a folder in a Git repository."))?
                            .scope();
                        let count = store.reconnect(&Scope::Repository(key), &to)?;
                        let title = nexus_agent_memory::scope_label(&to).title;
                        Ok(Some(format!("Moved {count} {} to {title}.", notes_word(count))))
                    },
                    cx,
                )
            });
            if let Err(error) = apply {
                eprintln!("Shared memory page closed: {error}");
            }
        })
        .detach();
    }
}

fn notes_word(count: usize) -> &'static str {
    if count == 1 { "note" } else { "notes" }
}

fn entry_result(found: bool, text: &str) -> io::Result<Option<String>> {
    if found {
        Ok(Some(text.into()))
    } else {
        Err(io::Error::other("That shared memory entry was not found."))
    }
}
