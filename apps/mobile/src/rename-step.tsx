import { StyleSheet } from "react-native";
import { TextInput } from "@/controls";
import { SheetRow, SheetTitle } from "@/sheet";
import { font, text, useTheme } from "@/theme";

/** A sheet's Rename step: the title in a field, then Save and Cancel. A chat's menu and a cloud row's use it. */
export function RenameStep({ value, onChange, onSave, onCancel, label }: {
  value: string;
  onChange: (value: string) => void;
  onSave: () => void;
  onCancel: () => void;
  /** What VoiceOver calls the field. */
  label: string;
}) {
  const theme = useTheme();
  return (
    <>
      <SheetTitle>Rename</SheetTitle>
      <TextInput
        style={[styles.input, { color: theme.foreground, backgroundColor: theme.screen, borderColor: theme.border }]}
        value={value}
        onChangeText={onChange}
        onSubmitEditing={onSave}
        autoFocus
        selectTextOnFocus
        returnKeyType="done"
        accessibilityLabel={label}
      />
      <SheetRow label="Save" tone={value.trim() ? "primary" : "muted"} onPress={onSave} />
      <SheetRow label="Cancel" tone="muted" onPress={onCancel} />
    </>
  );
}

const styles = StyleSheet.create({
  input: { ...text.base, fontFamily: font.regular, minHeight: 48, borderRadius: 14, borderWidth: 1, marginHorizontal: 16, marginBottom: 4, paddingHorizontal: 14 },
});
