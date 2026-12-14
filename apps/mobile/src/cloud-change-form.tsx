import { ScrollView, StyleSheet, useWindowDimensions } from "react-native";
import { Switch } from "@/controls";
import { Field, Footnote, Row } from "@/list";
import { Sheet, SheetTitle } from "@/sheet";
import { useTheme } from "@/theme";

export type ChangeForm =
  | { kind: "commit"; title: string; push: boolean }
  | { kind: "pull"; title: string; body: string };

export function CloudChangeForm({ form, busy, error, base, onChange, onClose, onSubmit }: {
  form: ChangeForm | undefined;
  busy: boolean;
  error: string | undefined;
  base: string | null;
  onChange: (form: ChangeForm) => void;
  onClose: () => void;
  onSubmit: () => void;
}) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const commit = form?.kind === "commit";
  const label = commit ? "Commit" : "Open pull request";
  const prompt = commit ? "Commit message" : "Pull request title";
  const field = [styles.field, { backgroundColor: theme.fill }];
  return (
    <Sheet solid visible={!!form} onClose={onClose}>
      {form ? <>
        <SheetTitle>{label}</SheetTitle>
        <ScrollView keyboardShouldPersistTaps="handled" style={{ maxHeight: height * 0.4 }}>
          <Field
            value={form.title}
            accessibilityLabel={prompt}
            placeholder={prompt}
            editable={!busy}
            onChangeText={(title) => onChange({ ...form, title })}
            style={field}
          />
          {form.kind === "commit" ? (
            <Row label="Push to GitHub" accessory={<Switch accessibilityLabel="Push to GitHub" value={form.push}
              disabled={busy} onValueChange={(push) => onChange({ ...form, push })} />} />
          ) : <>
            <Field
              value={form.body}
              accessibilityLabel="Pull request body"
              placeholder="Description"
              editable={!busy}
              multiline
              textAlignVertical="top"
              onChangeText={(body) => onChange({ ...form, body })}
              style={[...field, styles.body]}
            />
            <Footnote>{base ? `Commits and pushes this branch, then opens a pull request into ${base}.` : "Commits and pushes this branch before opening a pull request."}</Footnote>
          </>}
          {error ? <Footnote tone="danger">{error}</Footnote> : null}
        </ScrollView>
        <Row label={busy ? (commit ? "Committing…" : "Opening…") : label} tone="primary" center
          disabled={busy || !form.title.trim()} onPress={onSubmit} />
        <Row label="Cancel" tone="muted" center disabled={busy} onPress={onClose} />
      </> : null}
    </Sheet>
  );
}

const styles = StyleSheet.create({
  field: { marginHorizontal: 16, marginBottom: 8, borderRadius: 12 },
  body: { minHeight: 96, maxHeight: 160 },
});
