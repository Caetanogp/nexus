import type { MemoryConflict, MemoryConflictChoice, ProjectNoteDraft, ProjectNoteRow } from "@nexus/kit";
import { ScrollView, StyleSheet, Text } from "react-native";
import { TextInput } from "@/controls";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { CHOICE_LABELS, conflictLabel } from "@/project-memory-words";
import { font, text, useTheme } from "@/theme";

/** The longest body Gateway keeps: 64 KiB of UTF-8, so at most this many characters. */
const BODY_CHARS = 64 * 1024;

/** A note to read, with Edit and Delete when the person may write. */
export function NoteReader(props: { row: ProjectNoteRow | undefined; canWrite: boolean; onEdit: () => void; onDelete: () => void; onClose: () => void }) {
  const theme = useTheme();
  const { row } = props;
  return (
    <Sheet visible={!!row} onClose={props.onClose}>
      <SheetTitle>{row?.title ?? ""}</SheetTitle>
      <ScrollView style={styles.read}>
        <Text style={[styles.body, { color: theme.foreground }]} selectable>
          {row?.body ?? ""}
        </Text>
        {row?.pending ? <Text style={[styles.hint, { color: theme.muted }]}>Waiting to send.</Text> : null}
      </ScrollView>
      {props.canWrite ? <SheetRow label="Edit" tone="primary" onPress={props.onEdit} /> : null}
      {props.canWrite ? <SheetRow label="Delete" tone="danger" onPress={props.onDelete} /> : null}
      <SheetRow label="Close" tone="muted" onPress={props.onClose} />
    </Sheet>
  );
}

/** A note's title and text in a sheet. `draft` undefined closes it. The title may stay empty: the first line names it. */
export function NoteEditor(props: { heading: string; draft: ProjectNoteDraft | undefined; notice?: string; onDraft: (draft: ProjectNoteDraft) => void; onSave: () => void; onClose: () => void }) {
  const theme = useTheme();
  const draft = props.draft;
  const input = [styles.input, { color: theme.foreground, backgroundColor: theme.screen, borderColor: theme.border }];
  const empty = !draft?.body.trim();
  return (
    <Sheet visible={!!draft} onClose={props.onClose}>
      <SheetTitle>{props.heading}</SheetTitle>
      <TextInput
        style={[input, styles.title]}
        value={draft?.title ?? ""}
        onChangeText={(title) => draft && props.onDraft({ ...draft, title })}
        maxLength={200}
        placeholder="Title (optional)"
        placeholderTextColor={theme.muted}
        accessibilityLabel="Title"
      />
      <TextInput
        style={[input, styles.text]}
        value={draft?.body ?? ""}
        onChangeText={(body) => draft && props.onDraft({ ...draft, body })}
        multiline
        maxLength={BODY_CHARS}
        placeholder="What the project should remember"
        placeholderTextColor={theme.muted}
        autoFocus
        accessibilityLabel="Note"
      />
      {props.notice ? <Text style={[styles.hint, styles.notice, { color: theme.muted }]}>{props.notice}</Text> : null}
      <SheetRow label="Save" tone={empty ? "muted" : "primary"} onPress={() => !empty && props.onSave()} />
      <SheetRow label="Cancel" tone="muted" onPress={props.onClose} />
    </Sheet>
  );
}

/** A change that waits for review: why, the person's whole words, and the note as it is now, with the choices. */
export function ReviewSheet(props: { conflict: MemoryConflict | undefined; choices: MemoryConflictChoice[]; onChoose: (choice: MemoryConflictChoice) => void; onClose: () => void }) {
  const theme = useTheme();
  const { conflict } = props;
  const label = [styles.label, { color: theme.muted }];
  const body = [styles.body, { color: theme.foreground }];
  return (
    <Sheet visible={!!conflict} onClose={props.onClose}>
      <SheetTitle>{conflict ? conflictLabel(conflict) : ""}</SheetTitle>
      <ScrollView style={styles.review}>
        <Text style={label}>Your change</Text>
        <Text style={body} selectable>
          {conflict?.draft ? `${conflict.draft.title}\n\n${conflict.draft.body}` : "A delete"}
        </Text>
        {conflict?.current ? (
          <>
            <Text style={[label, styles.gap]}>The note now</Text>
            <Text style={body} selectable>{`${conflict.current.title}\n\n${conflict.current.body}`}</Text>
          </>
        ) : null}
      </ScrollView>
      {props.choices.map((choice) => (
        <SheetRow key={choice} label={CHOICE_LABELS[choice]} tone={choice === "discard" ? "danger" : "primary"} onPress={() => props.onChoose(choice)} />
      ))}
      <SheetRow label="Later" tone="muted" onPress={props.onClose} />
    </Sheet>
  );
}

const styles = StyleSheet.create({
  read: { maxHeight: 320, marginHorizontal: 20 },
  body: { ...text.base, fontFamily: font.regular },
  hint: { ...text.xs, fontFamily: font.regular, marginTop: 8 },
  notice: { marginHorizontal: 20, marginBottom: 8 },
  review: { maxHeight: 420, marginHorizontal: 20 },
  label: { ...text.xs, fontFamily: font.regular, marginBottom: 4 },
  gap: { marginTop: 16 },
  input: { ...text.base, fontFamily: font.regular, borderRadius: 14, borderWidth: 1, marginHorizontal: 16, paddingHorizontal: 14, paddingVertical: 12 },
  title: { marginBottom: 8 },
  text: { minHeight: 120, maxHeight: 240, textAlignVertical: "top" },
});
