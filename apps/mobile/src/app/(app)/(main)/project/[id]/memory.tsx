import { searchNotes, seenOf, type MemoryConflictChoice, type MemorySeen, type ProjectNoteDraft } from "@nexus/kit";
import { Redirect, useLocalSearchParams } from "expo-router";
import { useEffect, useState } from "react";
import { Alert } from "react-native";
import { Blank, Empty, Field, Footnote, LargeTitle, Page, Row, Section } from "@/list";
import { PROJECT_MEMORY } from "@/project-memory-flag";
import type { MemoryTicket } from "@/project-memory-scope";
import { NoteEditor, NoteReader, ReviewSheet } from "@/project-memory-sheets";
import { useProjectMemory } from "@/project-memory-state";
import { closesEditor, reviewBasis, reviewChoices } from "@/project-memory-view";
import { conflictLabel } from "@/project-memory-words";

/** A project's shared memory: its notes, a search, and the person's changes, which wait on the phone until they go. */
export default function ProjectMemory() {
  const { id } = useLocalSearchParams<{ id: string }>();
  if (!PROJECT_MEMORY || !id) return <Redirect href="/settings" />;
  return <MemoryPage projectId={id} />;
}

/**
 * An open editor: the scope it opened in, the note it edits and what the person saw then (none for a new note), and the
 * words.
 */
type Editing = { ticket?: MemoryTicket; noteId?: string; seen?: MemorySeen; original: ProjectNoteDraft; draft: ProjectNoteDraft; notice?: string };
const EMPTY: ProjectNoteDraft = { title: "", body: "", tags: [] };
const sameDraft = (a: ProjectNoteDraft, b: ProjectNoteDraft) => a.title === b.title && a.body === b.body && a.tags.join("\n") === b.tags.join("\n");
const REFUSED = "This change could not be kept now. Your words stay here: copy them before you close.";
const ENDED = "You signed in elsewhere or switched organization. This note was not saved: copy your words before you close.";
const GONE = "This note is no longer here. Copy your words before you close.";

function MemoryPage({ projectId }: { projectId: string }) {
  const memory = useProjectMemory(projectId);
  const [query, setQuery] = useState("");
  // Sheets hold IDs and the scope they opened in, never a copy of a note: they show the live row, and close when it,
  // or their scope, is gone.
  const [reading, setReading] = useState<{ id: string; seen: MemorySeen; ticket?: MemoryTicket }>();
  const [editing, setEditing] = useState<Editing>();
  const [reviewing, setReviewing] = useState<{ id: string; basis?: MemorySeen; ticket?: MemoryTicket }>();
  const { state, rows } = memory;
  const inScope = (ticket?: MemoryTicket) => !!ticket && ticket.key === memory.scope && ticket.live();
  const readRow = reading && inScope(reading.ticket) ? rows.find((row) => row.id === reading.id) : undefined;
  const conflict = reviewing && inScope(reviewing.ticket) ? state.conflicts.find((entry) => entry.id === reviewing.id) : undefined;

  // The note under an open sheet went (deleted, purged, access lost, another account): the reader and review close.
  // An editor's unsaved words go to review, and it closes only once they are kept; else it stays open to copy them.
  useEffect(() => {
    if (reading && (!readRow || state.held)) setReading(undefined);
    if (reviewing && (!conflict || state.held)) setReviewing(undefined);
    if (!editing || editing.notice) return;
    const unchanged = sameDraft(editing.draft, editing.original);
    if (!inScope(editing.ticket)) {
      if (unchanged) setEditing(undefined);
      else setEditing({ ...editing, notice: ENDED });
      return;
    }
    if (!editing.noteId) return;
    const gone = state.held || editing.seen?.generation !== state.generation || !rows.some((row) => row.id === editing.noteId);
    if (!gone) return;
    const outcome = unchanged || !editing.seen ? undefined : memory.edit(editing.ticket, editing.noteId, editing.draft, editing.seen);
    if (closesEditor(outcome, unchanged)) setEditing(undefined);
    else setEditing({ ...editing, notice: GONE });
  });

  const save = () => {
    if (!editing) return;
    const outcome = editing.noteId && editing.seen ? memory.edit(editing.ticket, editing.noteId, editing.draft, editing.seen) : memory.create(editing.ticket, editing.draft);
    if (closesEditor(outcome, false)) {
      setEditing(undefined);
      setReading(undefined);
    } else if (outcome === "refused") setEditing({ ...editing, notice: inScope(editing.ticket) ? REFUSED : ENDED });
  };
  // A new note's words are all the person's: during a hold its editor stays, so they can copy them. An edit's words
  // went to review above, and never show over a note the person can no longer read.
  const editor = (hideEdit: boolean) =>
    !hideEdit || (editing && !editing.noteId) ? (
      <NoteEditor
        heading={editing?.noteId ? "Edit note" : "New note"}
        draft={editing?.draft}
        notice={editing?.notice}
        onDraft={(draft) => setEditing((now) => (now ? { ...now, draft } : now))}
        onSave={save}
        onClose={() => setEditing(undefined)}
      />
    ) : null;

  if (memory.status === "off") return <><Blank title="Project memory is not on here" body="This Gateway does not offer project memory yet." />{editor(false)}</>;
  // A purge forgets the generation too (`forgetPurged`); lost access keeps it (`forgetNotes`).
  if (state.held && state.generation === null)
    return <><Blank title="This project's memory was cleared" body="Your waiting changes are kept for review." action={{ label: "Load it again", onPress: memory.refresh }} />{editor(true)}</>;
  if (memory.status === "forgotten" || state.held) return <><Blank title="You cannot read this project's memory" body="Your changes stay on this phone until your access comes back." />{editor(true)}</>;

  const shown = searchNotes(rows, query);
  const startEdit = () => {
    if (!readRow || !reading) return;
    const words = { title: readRow.title, body: readRow.body, tags: readRow.tags };
    setEditing({ ticket: reading.ticket, noteId: readRow.id, seen: reading.seen, original: words, draft: words });
  };
  const confirmDelete = () => {
    const target = reading;
    if (!target) return;
    Alert.alert("Delete this note?", "It goes for everyone in the project.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Delete",
        style: "destructive",
        onPress: () => {
          const outcome = memory.remove(target.ticket, target.id, target.seen);
          if (outcome === "refused") Alert.alert("Not deleted", "This change could not be kept now.");
          else if (closesEditor(outcome, false)) setReading(undefined);
        },
      },
    ]);
  };
  const choose = (choice: MemoryConflictChoice) => {
    if (!conflict || !reviewing) return;
    // Discard and save-new do not read the basis; "Apply again" is offered only with one.
    const basis = reviewing.basis ?? { revision: 0, generation: state.generation };
    if (closesEditor(memory.resolve(reviewing.ticket, conflict, choice, basis), false)) setReviewing(undefined);
  };

  return (
    <Page onRefresh={memory.refresh}>
      <LargeTitle>Memory</LargeTitle>
      {memory.status === "paused" ? <Footnote>Memory is off for this project. Your changes wait on this phone.</Footnote> : null}
      {state.conflicts.length ? (
        <Section title="To review">
          {state.conflicts.map((entry) => (
            <Row
              key={entry.id}
              label={entry.draft?.title || entry.current?.title || "A change"}
              detail={conflictLabel(entry)}
              onPress={() => setReviewing({ id: entry.id, basis: reviewBasis(state, entry), ticket: memory.ticket() })}
            />
          ))}
        </Section>
      ) : null}
      <Section>
        <Field value={query} onChangeText={setQuery} placeholder="Search notes" accessibilityLabel="Search notes" autoCorrect={false} />
      </Section>
      <Section>
        {memory.canWrite ? <Row label="New note" tone="primary" onPress={() => setEditing({ ticket: memory.ticket(), original: EMPTY, draft: EMPTY })} /> : null}
        {shown.length === 0 ? <Empty>{query ? "No note holds these words." : "This project keeps no notes yet."}</Empty> : null}
        {shown.map((row) => (
          <Row
            key={row.id}
            label={row.title}
            detail={row.body.split("\n").find((line) => line.trim()) ?? ""}
            value={row.pending ? "Waiting" : undefined}
            onPress={() => setReading({ id: row.id, seen: seenOf(state, row), ticket: memory.ticket() })}
          />
        ))}
      </Section>
      <NoteReader row={editing ? undefined : readRow} canWrite={memory.canWrite} onEdit={startEdit} onDelete={confirmDelete} onClose={() => setReading(undefined)} />
      {editor(false)}
      <ReviewSheet
        conflict={conflict}
        choices={conflict && reviewing ? reviewChoices(memory.choices(conflict), reviewBasis(state, conflict) && reviewing.basis, memory.canWrite) : []}
        onChoose={choose}
        onClose={() => setReviewing(undefined)}
      />
    </Page>
  );
}
