import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { haptic } from "@/haptics";
import { hiddenKindLabel, type HiddenAuthor } from "@/hidden-authors";
import { Page, Row, Section } from "@/list";
import { useHideReport } from "@/report-sheet";
import { font, text, useTheme } from "@/theme";
import { useToast } from "@/toast";
import { useHiddenAuthors } from "@/use-hidden-authors";

/**
 * Privacy › Hidden people and content: everyone and everything this account hid on this phone (App Review 1.2), newest
 * first, each with Unhide. A hide whose report to Nexus's team did not send has Try again. The list lasts past a
 * sign-out and stays on this phone (`hidden-store.ts`).
 */
export default function HiddenContent() {
  const theme = useTheme();
  const toast = useToast();
  const { hidden, unhide } = useHiddenAuthors();
  const { retry } = useHideReport();
  const [sending, setSending] = useState<string>();
  const entries = [...hidden].sort((a, b) => b.hiddenAt.localeCompare(a.hiddenAt));

  const again = (entry: HiddenAuthor) => {
    if (sending) return;
    haptic("tap");
    setSending(entry.key);
    void retry(entry)
      .then((sent) => toast(sent ? { text: "Reported. Thanks for telling us.", icon: "flag" } : { text: "The report did not send. Try again.", haptic: "error" }))
      .finally(() => setSending(undefined));
  };

  return (
    <Page>
      <Section footer={entries.length ? "Hidden content stays hidden on this phone, also after you sign out. Unhide shows it again." : undefined}>
        {entries.length ? (
          entries.map((entry) => {
            const unsent = entry.report === "failed" || (!!entry.unsent && entry.report !== "sent");
            return (
              <Row
                key={entry.key}
                label={entry.label}
                detail={[hiddenKindLabel(entry), unsent ? (sending === entry.key ? "Sending the report…" : "Report not sent") : undefined].filter(Boolean).join(" · ")}
                accessory={
                  <View style={styles.actions}>
                    {unsent ? (
                      <Pressable accessibilityRole="button" accessibilityLabel={`Try again, report ${entry.label}`} hitSlop={6}
                        style={[styles.pill, { backgroundColor: theme.fill }]} onPress={() => again(entry)}>
                        <Text style={[styles.pillText, { color: theme.foreground }]}>Try again</Text>
                      </Pressable>
                    ) : null}
                    <Pressable accessibilityRole="button" accessibilityLabel={`Unhide ${entry.label}`} hitSlop={6}
                      style={[styles.pill, { backgroundColor: theme.fill }]}
                      onPress={() => {
                        haptic("tap");
                        unhide(entry.key);
                        toast({ text: `${entry.label} is shown again`, icon: "check" });
                      }}>
                      <Text style={[styles.pillText, { color: theme.foreground }]}>Unhide</Text>
                    </Pressable>
                  </View>
                }
              />
            );
          })
        ) : null}
      </Section>
      {entries.length ? null : (
        <View style={styles.empty}>
          <Text style={[styles.emptyTitle, { color: theme.foreground }]}>Nothing hidden</Text>
          <Text style={[styles.emptyText, { color: theme.muted }]}>
            When you hide someone's shared chats, pages or comments, they are listed here, so you can show them again.
          </Text>
        </View>
      )}
    </Page>
  );
}

const styles = StyleSheet.create({
  actions: { flexDirection: "row", gap: 8 },
  pill: { minHeight: 36, paddingHorizontal: 14, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  pillText: { ...text.sm, fontFamily: font.medium },
  empty: { gap: 8, paddingHorizontal: 20, paddingTop: 24 },
  emptyTitle: { ...text.lg, fontFamily: font.medium },
  emptyText: { ...text.base, fontFamily: font.regular },
});
