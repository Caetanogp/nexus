import { router } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { useCore, useStored } from "./auth";
import type { CloudAttachment } from "./cloud-attachments";
import type { ComputerPresence } from "@nexus/kit/computer-types";
import { computerState, issueText, linkStateWords, shortComputerName, STATE_WORDS, trustContext } from "./computer-status";
import { RemoteChoice, RemoteSection, SettingsNote } from "./remote-settings-ui";
import { useComputerLinkState } from "./use-computer-links";
import { useComputers } from "./computers";
import { keepCloudDraft, keepRunOnContinuation, transferDraft } from "./connection-intent";
import { haptic } from "./haptics";
import { Icon } from "./icon";
import { Sheet, SheetRow, SheetTitle } from "./sheet";
import { font, text, useTheme } from "./theme";
import { useCloud } from "./cloud-store";

/** Run on is available only before a session starts. Existing sessions keep their origin. */
export function RunOn({ computerId, draft = "", attachments, onLeaveChat, canRunOnComputer = true, disabled = false, compact = false }: {
  computerId?: string;
  draft?: string;
  attachments?: () => readonly CloudAttachment[];
  onLeaveChat?: () => void;
  canRunOnComputer?: boolean;
  disabled?: boolean;
  /** Only the computer's mark and name, for a composer that already says where it runs. */
  compact?: boolean;
}) {
  const theme = useTheme();
  const core = useCore();
  const kept = useStored<string>("choice", "run-on");
  const [open, setOpen] = useState(false);
  const computers = useComputers();
  const cloud = useCloud(core, open);
  const selected = computers.computers.find((c) => c.computerId === computerId);
  const choose = (id?: string) => {
    if (disabled) return;
    if (id && !canRunOnComputer) { Alert.alert("Computer sessions accept text", "Remove attachments before choosing a computer. Your message will stay here."); return; }
    setOpen(false);
    kept.save(id ?? "chat");
    if (id === computerId) return;
    transferDraft(core, draft);
    if (id) onLeaveChat?.();
    haptic("selection");
    router.replace({ pathname: "/session/[id]", params: { id: "new", runOn: id ? "computer" : "chat", ...(id ? { computer: id } : {}) } });
  };
  return <>
    <Pressable style={({ pressed }) => [styles.chip, compact && styles.compact, { opacity: disabled ? 0.4 : pressed ? 0.65 : 1 }]} disabled={disabled} onPress={() => { haptic("tap"); Keyboard.dismiss(); void computers.refresh(); setOpen(true); }} accessibilityRole="button" accessibilityState={{ disabled }} accessibilityLabel={`Run on ${computerId ? selected?.name ?? "Computer" : "Chat"}`}>
      <Icon name={computerId ? compact ? "computer" : "agents" : "compose"} size={15} color={theme.muted} />
      <Text style={[styles.label, { color: compact ? theme.muted : theme.foreground }]} numberOfLines={1}>{compact ? "" : "Run on · "}{computerId ? shortComputerName(selected?.name ?? "Computer") : "Chat"}</Text>
      <Icon name="chevron" size={10} color={theme.muted} />
    </Pressable>
    <Sheet visible={open} onClose={() => setOpen(false)}>
      <SheetTitle>Run on</SheetTitle>
      <ScrollView style={styles.options} keyboardShouldPersistTaps="handled">
        <RemoteChoice icon="compose" label="Chat" detail="Ask Nexus here, on this phone" selected={!computerId} onPress={() => choose()} />
        {cloud.availability === "ready" ? <RemoteChoice icon="globe" label="Cloud" detail="Run an agent in a cloud sandbox" opens onPress={() => {
          if (disabled) return;
          keepCloudDraft(core, { text: draft, attachments: attachments?.() ?? [], started: onLeaveChat });
          setOpen(false);
          haptic("selection");
          router.push("/cloud-sessions/new");
        }} /> : null}
        {cloud.availability === "error" ? <RemoteChoice icon="refresh" label="Cloud" detail="Couldn't check Cloud. Tap to try again." onPress={cloud.refresh} /> : null}
        {cloud.availability === "unknown" ? <RemoteChoice icon="globe" label="Cloud" detail="Checking availability…" disabled onPress={() => undefined} /> : null}
        {computers.computers.length || computers.issues.length ? <RemoteSection>Your computers</RemoteSection> : null}
        {computers.computers.map((computer) => <ComputerChoice key={computer.computerId} computer={computer} awake={computers.awake(computer)} selected={computerId === computer.computerId} onPress={() => choose(computer.computerId)} />)}
        {/* Listed but not usable here: shown with why, and not a choice. Computers says what fixes it. */}
        {computers.issues.map((issue, n) => <RemoteChoice key={`${issue.computerId}:${n}`} icon="computer" label={issue.name} detail={issueText(issue.problem, undefined, trustContext(issue, computers.pending, computers.gatewayWaits))} disabled onPress={() => undefined} />)}
        {computers.issues.length ? <RemoteChoice icon="settings" label="Fix in Computers" opens onPress={() => { haptic("tap"); setOpen(false); router.push("/computers"); }} /> : null}
        {computers.error && !computers.needsPairing ? <SettingsNote icon="warning">{computers.error}</SettingsNote> : null}
        {/* Gateway vouches for the person's devices: their computers list here with no scan. */}
        {computers.gateway && !computers.needsPairing ? null : <RemoteChoice icon={computers.gateway ? "scan" : "plus"} label={computers.gateway ? "Set up this phone again" : "Connect a computer"} opens onPress={() => {
          haptic("tap");
          setOpen(false);
          if (canRunOnComputer) keepRunOnContinuation(core, () => {
            transferDraft(core, draft);
            onLeaveChat?.();
          });
          router.push({ pathname: "/connect", params: { from: "run-on", ...(canRunOnComputer ? {} : { returnOnly: "1" }) } });
        }} />}
      </ScrollView>
    </Sheet>
  </>;
}
/**
 * A computer in Run on, in the words the composer's header uses: its live link when this phone has one ("Online · same
 * network", "Asleep"), else its presence on Gateway. The dot is the only colour: green when it can take a session now.
 */
function ComputerChoice({ computer, awake, selected, onPress }: { computer: ComputerPresence; awake: boolean; selected: boolean; onPress: () => void }) {
  const theme = useTheme();
  const link = useComputerLinkState(computer.computerId);
  const state = computerState(computer, awake);
  const usable = state !== "off" && (link ? link.kind === "direct" || link.kind === "relay" : state === "online");
  const words = state !== "off" && link ? linkStateWords(link) : STATE_WORDS[state];
  return <RemoteChoice icon="computer" dot={usable ? theme.success : undefined} label={computer.name}
    detail={words} selected={selected} onPress={onPress} />;
}
const styles = StyleSheet.create({ chip: { minHeight: 44, flexDirection: "row", alignItems: "center", gap: 7, alignSelf: "flex-start", paddingHorizontal: 16 }, compact: { flexShrink: 1, maxWidth: "100%", gap: 5, paddingLeft: 10, paddingRight: 4 }, label: { ...text.secondary, fontFamily: font.medium, flexShrink: 1 }, options: { maxHeight: 420 }, note: { ...text.secondary, fontFamily: font.regular, paddingHorizontal: 20, paddingVertical: 8 } });
