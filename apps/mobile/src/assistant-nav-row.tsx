import type { AgentClient, AgentConversation } from "@nexus/kit";
import { useEffect, useState, useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";
import { activityOf, subscribe } from "@/assistant-activity";
import { AssistantMark } from "@/assistant-mark";
import { rowLabel, rowState, unreadPill, type RowState, type Seen } from "@/assistant-row";
import { useAuth, useStored } from "@/auth";
import { NavRow } from "@/nav-row";
import { ACCESSIBILITY_FONT_SCALE } from "@/text-size";
import { font, useTheme } from "@/theme";

/**
 * Nexus's row at the top of the drawer, with its states by shape (A21·c): the mark at 16 pt, thinking while an answer
 * streams, the unread count in its pill, and "Needs you" when its chat waits on an approval. Each time the drawer opens,
 * and each time the screen shows replies or an answer ends, it reads the kept conversation (`assistant-row.ts` says what
 * counts). A read that fails leaves the row as it was.
 */
export function AssistantNavRow({
  agent,
  opened,
  selected,
  label,
  hiddenForMembers,
  onPress,
}: {
  agent: AgentClient;
  opened: boolean;
  selected: boolean;
  label: string;
  hiddenForMembers?: boolean;
  onPress: () => void;
}) {
  const theme = useTheme();
  const { org } = useAuth();
  const kept = useStored<string>("cache", "agent-conversation");
  const seenStore = useStored<Seen>("cache", "assistant-seen");
  const activity = useSyncExternalStore(subscribe, () => activityOf(org));
  const [row, setRow] = useState<RowState>({ unread: 0, needsYou: false });

  useEffect(() => {
    // While an answer streams the screen is the one to look at: the row reads again when it ends.
    if (!opened || activity.streaming) return;
    const controller = new AbortController();
    const conversation = kept.load();
    const read = conversation ? agent.conversation(conversation, controller.signal).catch(() => undefined) : Promise.resolve(undefined);
    void read.then((answer: AgentConversation | undefined) => {
      if (controller.signal.aborted || (conversation && !answer)) return;
      const next = rowState({ conversation, read: answer, seen: seenStore.load() });
      if (next.baseline) seenStore.save(next.baseline);
      setRow(next);
    });
    return () => controller.abort();
  }, [opened, activity.streaming, activity.seen, agent, kept, seenStore]);

  const thinking = activity.streaming;
  return (
    <NavRow
      leading={
        <View style={styles.markSlot}>
          <AssistantMark size={16} thinking={thinking} />
        </View>
      }
      label={label}
      detail={hiddenForMembers ? "Hidden for members" : undefined}
      badge={unreadPill(row.unread)}
      trailing={row.needsYou ? <NeedsYou color={theme.foreground} /> : null}
      selected={selected}
      onPress={onPress}
      accessibilityLabel={hiddenForMembers ? `${rowLabel({ ...row, thinking })}, Hidden for members` : rowLabel({ ...row, thinking })}
    />
  );
}

/** A filled dot and its words: the row's Needs you (A21·c). */
function NeedsYou({ color }: { color: string }) {
  return (
    <View style={styles.needs} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <View style={[styles.dot, { backgroundColor: color }]} />
      <Text style={[styles.needsText, { color }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>
        Needs you
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  needs: { flexDirection: "row", alignItems: "center", gap: 6 },
  dot: { width: 7, height: 7, borderRadius: 3.5 },
  needsText: { fontSize: 13, lineHeight: 18, fontFamily: font.regular },
  // The leading slot is 18 pt.
  markSlot: { width: 18, alignItems: "center", justifyContent: "center" },
});
