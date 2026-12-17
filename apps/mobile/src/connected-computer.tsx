import { useEffect, useRef, useState, type ReactNode } from "react";
import { ActivityIndicator, StyleSheet, Text, View } from "react-native";
import { UNCONFIRMED_TEXT } from "./code-sessions";
import { ConnectButton, ConnectHeader, ConnectMessage } from "./connect-controls";
import { issueText, trustContext } from "./computer-status";
import { useComputers } from "./computers";
import { haptic } from "./haptics";
import { Icon } from "./icon";
import { font, text, useTheme } from "./theme";

type Target = { kind: "computer"; id: string; deviceId: string } | { kind: "device"; id: string };

/** How long an approved computer may take to show up, listed and verified, before the screen says why it has not. */
export const CONNECT_WAIT_MS = 20_000;
/** How often Computers is read while it waits. */
const CONNECT_POLL_MS = 3000;

/**
 * An approved computer, as connected only once Gateway lists it and this phone verifies it. Until then it waits; past
 * {@link CONNECT_WAIT_MS} it says why (`computer-status.ts`). `celebrate`: the success haptic when it connects.
 * `openWhenReady`: once it is awake with Remote control on, open it with `onOpen`, with no tap.
 */
export function ConnectedComputer({ target, name, onOpen, onDone, waiting, celebrate, openWhenReady }: {
  target: Target;
  name: string;
  onOpen?: (computerId: string) => void;
  onDone?: () => void;
  waiting?: ReactNode;
  celebrate?: boolean;
  openWhenReady?: boolean;
}) {
  const computers = useComputers();
  const theme = useTheme();
  const computer = computers.computers.find((entry) => target.kind === "computer"
    ? entry.computerId === target.id && entry.runnerDeviceId === target.deviceId
    : entry.runnerDeviceId === target.id);
  // Listed, but it does not verify here: the reason to show once it is late.
  const issue = computer ? undefined : computers.issues.find((entry) => target.kind === "computer" ? entry.computerId === target.id : entry.runnerDeviceId === target.id);
  const ready = computer && computers.awake(computer);
  const [late, setLate] = useState(false);
  const { refresh } = computers;

  // Read Computers often while the computer has not shown up, for {@link CONNECT_WAIT_MS}; then say why and stop. A
  // return to the screen or the foreground reads again.
  useEffect(() => {
    if (computer) return;
    const poll = setInterval(() => void refresh(), CONNECT_POLL_MS);
    const timer = setTimeout(() => { setLate(true); clearInterval(poll); }, CONNECT_WAIT_MS);
    return () => { clearInterval(poll); clearTimeout(timer); };
  }, [computer, refresh]);
  const celebrated = useRef(false);
  useEffect(() => {
    if (!computer || !celebrate || celebrated.current) return;
    celebrated.current = true;
    haptic("success");
  }, [computer, celebrate]);
  const opened = useRef(false);
  useEffect(() => {
    if (!openWhenReady || !onOpen || !ready || !computer || opened.current) return;
    opened.current = true;
    onOpen(computer.computerId);
  }, [openWhenReady, onOpen, ready, computer]);

  let message = `Waiting for ${name} to appear in this organization.`;
  if (computer) {
    if (!computer.enabled) message = `Turn on Remote control in Settings → Devices on ${name}.`;
    else if (!ready) message = `Wake ${name} and keep Nexus open to control it.`;
  } else if (late) {
    message = issue ? issueText(issue.problem, undefined, trustContext(issue, computers.pending, computers.gatewayWaits)) : computers.approver ? UNCONFIRMED_TEXT : computers.error
      ?? `${name} hasn't shown up yet. Make sure Nexus is open on it, signed in to this account and organization.`;
  }

  return <>
    <ConnectHeader title={computer ? "Computer connected" : waiting ? "Computer approved" : late ? `${name} isn't connected yet` : `Waiting for ${name}…`}
      icon={computer || waiting ? "check" : late ? "link" : "computer"} />
    {computer && <View style={[styles.computer, { backgroundColor: theme.card, borderColor: theme.border }]}>
      <View style={[styles.tile, { backgroundColor: theme.fill }]}>
        <Icon name="computer" color={theme.foreground} size={20} />
      </View>
      <View style={styles.identity}>
        <Text style={[styles.name, { color: theme.foreground }]}>{name}</Text>
        <Text style={[styles.detail, { color: theme.muted }]}>{computer.enabled ? "Paired · Remote control on" : "Paired · Remote control off"}</Text>
      </View>
    </View>}
    {!computer && waiting}
    {!computer && !late && !waiting && <ActivityIndicator accessibilityLabel={`Waiting for ${name}`} color={theme.muted} />}
    {!ready && <ConnectMessage>{message}</ConnectMessage>}
    <View style={styles.actions}>
      {onOpen && ready && <ConnectButton label="Start a session" icon="forward" primary onPress={() => onOpen(computer.computerId)} />}
      {onDone && <ConnectButton label="Done" icon="check" primary={!onOpen || !ready} onPress={onDone} />}
    </View>
  </>;
}

const styles = StyleSheet.create({
  computer: { flexDirection: "row", alignItems: "center", gap: 12, padding: 16, borderRadius: 16, borderWidth: StyleSheet.hairlineWidth },
  tile: { width: 36, height: 36, borderRadius: 10, alignItems: "center", justifyContent: "center" },
  identity: { flex: 1, gap: 2 },
  name: { ...text.body, fontFamily: font.medium },
  detail: { ...text.secondary, fontFamily: font.regular },
  actions: { gap: 8 },
});
