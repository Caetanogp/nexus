import { Pressable, ScrollView, StyleSheet } from "react-native";
import { CloudSideChatSheet } from "@/cloud-side-chat-sheet";
import type { SteerTarget } from "@/cloud-steer";
import { Icon } from "@/icon";
import { Busy, Footnote } from "@/list";
import { pressedFill, ripple } from "@/press";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { useTheme } from "@/theme";

export type EndAction = "archive" | "delete";
export type CloudSessionMenuStep = { kind: "menu" } | { kind: "sideChats" } | { kind: "warning"; action: EndAction; machineId: string; worktrees: string[] }
  | { kind: "held"; machineId: string; why: string };

export function CloudSessionMenuButton({ disabled, loading, onPress }: { disabled: boolean; loading: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Pressable accessibilityRole="button" accessibilityLabel="Cloud session actions" accessibilityState={{ disabled, busy: loading }}
      disabled={disabled} onPress={onPress} android_ripple={ripple(theme)}
      style={({ pressed }) => [styles.button, pressed && pressedFill(theme)]}>
      {loading ? <Busy /> : <Icon name="more" size={18} color={theme.foreground} />}
    </Pressable>
  );
}

export function CloudSessionMenu({ step, title, canSleep, target, onAsk, onClose, onSleep, onEnd }: {
  step: CloudSessionMenuStep | null;
  title: string;
  canSleep: boolean;
  target: SteerTarget;
  onAsk: () => void;
  onClose: () => void;
  onSleep: (force: boolean) => void;
  onEnd: (action: EndAction, force: boolean) => void;
}) {
  return <Sheet visible={step !== null} onClose={onClose}>
    {step?.kind === "warning" ? (
      <CloudEndWarning step={step} onClose={onClose} onEnd={onEnd} />
    ) : step?.kind === "held" ? (
      <CloudSleepHeld why={step.why} onClose={onClose} onSleep={() => onSleep(true)} />
    ) : step?.kind === "sideChats" ? (
      <CloudSideChatSheet key={`${target.machineId}:${target.threadId}`} target={target} />
    ) : (
      <>
        <SheetTitle>{title}</SheetTitle>
        <SheetRow label="Ask about this session" onPress={onAsk} />
        {canSleep ? <SheetRow label="Put to sleep" onPress={() => onSleep(false)} /> : null}
        <SheetRow label="Archive" onPress={() => onEnd("archive", false)} />
        <SheetRow label="Delete" tone="danger" onPress={() => onEnd("delete", false)} />
        <Footnote>Archive and Delete permanently remove the cloud machine and its files.</Footnote>
      </>
    )}
  </Sheet>;
}

export type CloudEndWarningStep = Extract<CloudSessionMenuStep, { kind: "warning" }>;

/**
 * The warning before Archive or Delete ends a machine that may hold unpushed work, for a sheet: the session's menu and
 * a list row's long press (`cloud-row-menu.tsx`) show the same one.
 */
export function CloudEndWarning({ step, onClose, onEnd }: {
  step: CloudEndWarningStep;
  onClose: () => void;
  onEnd: (action: EndAction, force: boolean) => void;
}) {
  return <>
    {step.worktrees.length ? <>
      <SheetTitle>These worktrees have commits that aren't on GitHub:</SheetTitle>
      <ScrollView style={styles.worktrees}>
        {step.worktrees.map((path) => <Footnote key={path}>{path}</Footnote>)}
      </ScrollView>
    </> : <>
      <SheetTitle>The phone can't check this machine for commits that aren't on GitHub.</SheetTitle>
      <Footnote>To keep unpushed work, push it from the desktop first.</Footnote>
    </>}
    <Footnote>This permanently deletes the cloud machine and its files.</Footnote>
    <SheetRow label="Keep the session" onPress={onClose} />
    <SheetRow label={step.action === "archive" ? "Archive anyway" : "Delete anyway"} tone="danger" onPress={() => onEnd(step.action, true)} />
  </>;
}

/**
 * Put to sleep, refused by the machine's host: `why` is the host's words for the work that holds it. The person keeps
 * the machine awake (it sleeps by itself once the work ends), or puts it to sleep anyway, which cuts that work.
 */
export function CloudSleepHeld({ why, onClose, onSleep }: { why: string; onClose: () => void; onSleep: () => void }) {
  return <>
    <SheetTitle>{why}</SheetTitle>
    <Footnote>It goes to sleep by itself once this work is done. Sleeping now stops the work.</Footnote>
    <SheetRow label="Keep it awake" onPress={onClose} />
    <SheetRow label="Sleep anyway" tone="danger" onPress={onSleep} />
  </>;
}

const styles = StyleSheet.create({
  button: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center", overflow: "hidden" },
  worktrees: { maxHeight: 180 },
});
