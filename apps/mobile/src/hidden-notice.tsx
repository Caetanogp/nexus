import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { haptic } from "@/haptics";
import { hiddenNoticeText, type HiddenAuthor } from "@/hidden-authors";
import { useHideReport } from "@/report-sheet";
import { font, text, useTheme } from "@/theme";

/**
 * In place of shared content whose author the person hid: what happened, and Undo. It says Nexus's team was told only
 * once the report went; after a failure it says so, with Try again.
 */
export function HiddenNotice({ entry }: { entry: HiddenAuthor }) {
  const theme = useTheme();
  const { retry, unhide } = useHideReport();
  const [sending, setSending] = useState(false);
  const failed = entry.report === "failed";
  const again = () => {
    if (sending) return;
    haptic("tap");
    setSending(true);
    void retry(entry).then((sent) => haptic(sent ? "success" : "error")).finally(() => setSending(false));
  };
  return (
    <View style={styles.box} accessibilityLiveRegion="polite">
      <Text style={[styles.title, { color: theme.foreground }]} accessibilityRole="header">You hid content from this author</Text>
      <Text style={[styles.text, { color: failed ? theme.danger : theme.muted }]}>{sending ? "Sending the report…" : hiddenNoticeText(entry)}</Text>
      <View style={styles.actions}>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Undo, show content from this author"
          hitSlop={6}
          style={[styles.pill, { backgroundColor: theme.fill }]}
          onPress={() => { haptic("tap"); unhide(entry.key); }}
        >
          <Text style={[styles.pillText, { color: theme.foreground }]}>Undo</Text>
        </Pressable>
        {failed ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Try again, send the report to Nexus's team"
            accessibilityState={{ busy: sending }}
            hitSlop={6}
            style={[styles.pill, { backgroundColor: theme.fill }]}
            onPress={again}
          >
            <Text style={[styles.pillText, { color: theme.foreground }]}>Try again</Text>
          </Pressable>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  box: { gap: 12, padding: 24 },
  title: { ...text.lg, fontFamily: font.medium },
  text: { ...text.base, fontFamily: font.regular },
  actions: { flexDirection: "row", gap: 12 },
  pill: { alignSelf: "flex-start", minHeight: 44, minWidth: 88, paddingHorizontal: 20, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  pillText: { ...text.base, fontFamily: font.medium },
});
