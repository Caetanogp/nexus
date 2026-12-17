import type { ComputerPresence } from "@nexus/kit/computer-types";
import { router } from "expo-router";
import { useState } from "react";
import { ActivityIndicator, Alert, StyleSheet, View } from "react-native";
import { useAuth, useCore } from "@/auth";
import { CONFIRM_HREF, confirmLabel, UNCONFIRMED_TEXT } from "@/code-sessions";
import { ConnectButton, ConnectHeader } from "@/connect-controls";
import { computerState, issueFix, issueText, linkStateText, linkStateWords, LIST_REMOVAL_UNSUPPORTED, onlineText, removals, REMOVE_AND_REVOKE, REMOVE_FROM_LIST, removeFromListText, removeText, STATE_DETAIL, STATE_WORDS, trustContext } from "@/computer-status";
import { listRemovalAvailable, removeComputer, removeFromList, useComputers } from "@/computers";
import { haptic } from "@/haptics";
import { Footnote, Page, Row, Section } from "@/list";
import { useOrgs } from "@/org-switcher";
import { orgLabel, orgSwitchKey } from "@/orgs";
import { RowMenu, type RowAction } from "@/row-menu";
import { useTheme } from "@/theme";
import { useToast } from "@/toast";

export default function Computers() {
  const computers = useComputers({ poll: true });
  const theme = useTheme();
  const { switchOrg, gateway } = useAuth();
  const core = useCore();
  const toast = useToast();
  const { orgs } = useOrgs(computers.issues.some((issue) => issue.problem.reason === "organization"));
  const [switching, setSwitching] = useState(false);
  const [removing, setRemoving] = useState<string>();
  const loading = computers.at === 0 && !computers.error && !computers.needsPairing;
  const empty = !loading && !computers.computers.length && !computers.issues.length && !computers.pending.length && (!computers.error || computers.needsPairing);
  const orgOf = (tenantId: string) => orgs?.find((org) => org.id === tenantId);
  const switchTo = (tenantId: string) => {
    if (switching) return;
    const org = orgOf(tenantId);
    setSwitching(true);
    haptic("selection");
    switchOrg(org ? orgSwitchKey(org) : tenantId).catch((e: unknown) => {
      haptic("error");
      Alert.alert("Couldn't switch organization", e instanceof Error ? e.message : String(e));
    }).finally(() => setSwitching(false));
  };
  // Remove from list: the computer leaves the list, and its device stays. Say so before, in plain words.
  const removeListed = (computer: { computerId: string; name: string }) => {
    haptic("longPress");
    Alert.alert(`Remove ${computer.name} from the list?`, removeFromListText(computer.name), [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", onPress: () => {
        if (!core || !gateway) return;
        setRemoving(computer.computerId);
        removeFromList(core, gateway, computer.computerId).then((result) => {
          if (result === "removed") toast({ text: `Removed ${computer.name} from the list`, icon: "computer", haptic: "success" });
          else {
            haptic("error");
            Alert.alert(`Couldn't remove ${computer.name}`, result === "online" ? onlineText(computer.name) : LIST_REMOVAL_UNSUPPORTED);
          }
          void computers.refresh();
        }, (e: unknown) => {
          haptic("error");
          Alert.alert(`Couldn't remove ${computer.name}`, e instanceof Error ? e.message : String(e));
        }).finally(() => setRemoving(undefined));
      } },
    ]);
  };
  // The menu's removals for one computer (`removals`): Remove from list for an offline one, and Remove and revoke for
  // a verified one.
  const listRemoval = listRemovalAvailable(gateway);
  const menu = (computer: { computerId: string; name: string; expiresAt?: number }, verified?: ComputerPresence): RowAction[] =>
    removals({ offline: computers.offline(computer), listRemoval, verified: !!verified }).map((kind) => kind === "list"
      ? { key: "list", label: REMOVE_FROM_LIST, icon: { ios: "minus.circle", android: "remove_circle_outline" }, onPress: () => removeListed(computer) }
      : { key: "revoke", label: REMOVE_AND_REVOKE, icon: { ios: "trash", android: "delete" }, destructive: true, onPress: () => verified && remove(verified) });
  // Remove and revoke revokes the computer's device: say so before, in plain words.
  const remove = (computer: ComputerPresence) => {
    haptic("longPress");
    Alert.alert(`Remove and revoke ${computer.name}?`, removeText(computer.name, computer.runnerDeviceId === computers.approvedBy), [
      { text: "Cancel", style: "cancel" },
      { text: "Revoke", style: "destructive", onPress: () => {
        if (!core || !gateway) return;
        setRemoving(computer.computerId);
        removeComputer(core, gateway, computer.runnerDeviceId).then(() => {
          toast({ text: `Removed ${computer.name}`, icon: "computer", haptic: "success" });
          void computers.refresh();
        }, (e: unknown) => {
          haptic("error");
          Alert.alert(`Couldn't remove ${computer.name}`, e instanceof Error ? e.message : String(e));
        }).finally(() => setRemoving(undefined));
      } },
    ]);
  };
  // Listed by Gateway, but not usable here: each says why and what fixes it.
  const issues = computers.issues.length ? (
    <Section title="Can't use from this phone">
      {computers.issues.map((issue, n) => {
        const { problem } = issue;
        const org = problem.reason === "organization" ? orgOf(problem.tenantId) : undefined;
        // Remove from list only: an unverified listing names no device this phone could revoke.
        const actions = issue.computerId ? menu(issue) : [];
        // The step that fixes it, given what this phone knows about trust: Trust Gateway's list is its own row above.
        const context = trustContext(issue, computers.pending, computers.gatewayWaits);
        const fix = issueFix(problem, context);
        const approval = fix === "approve" ? computers.pending.find((device) => device.id === issue.runnerDeviceId)?.approval : undefined;
        const go = fix === "switch" && problem.reason === "organization" ? () => switchTo(problem.tenantId)
          : fix === "confirm" || fix === "connect" ? () => { haptic("tap"); router.push(fix === "confirm" ? CONFIRM_HREF : "/computers/connect"); }
            : approval ? () => { haptic("tap"); router.push({ pathname: "/computers/connect", params: { approve: approval } }); }
              : undefined;
        return <RowMenu key={`${issue.computerId}:${n}`} title={issue.name} actions={actions}>{(onLongPress) => <Row
          label={issue.name}
          icon="computer"
          detail={issueText(problem, org ? orgLabel(org) : undefined, context)}
          value={fix === "switch" ? "Switch" : fix === "approve" && go ? "Approve" : go ? "Fix" : undefined}
          valueTone="primary"
          accessory={removing === issue.computerId ? <ActivityIndicator color={theme.muted} /> : problem.reason === "organization" && switching ? <ActivityIndicator color={theme.muted} /> : undefined}
          onPress={go}
          onLongPress={onLongPress}
          accessibilityActions={actions.map((action) => ({ name: action.key, label: action.label }))}
          onAccessibilityAction={({ nativeEvent }) => actions.find((action) => action.key === nativeEvent.actionName)?.onPress()}
        />}</RowMenu>;
      })}
    </Section>
  ) : null;
  // Trusted on Gateway, but its approver is not confirmed here: no computer is trusted and no session opens until it is.
  const confirm = computers.approver ? (
    <Section title="Finish setting up this phone" footer={UNCONFIRMED_TEXT}>
      <Row label={confirmLabel(computers.approver.name)} icon="keys" detail="Type the fingerprint it shows in Settings → Devices." href={CONFIRM_HREF} />
    </Section>
  ) : null;
  // Gateway offers to trust every device the person signs in on. This phone keeps approvals until the person opts in.
  const trustGateway = computers.gatewayWaits ? (
    <Section title="Device trust" footer="Nexus Gateway now trusts every device you sign in on, with no approval. This phone keeps asking for approvals until you choose otherwise here.">
      <Row label="Trust Gateway's list" icon="keys" value="Trust" valueTone="primary" onPress={() => { haptic("selection"); computers.trustGateway(); }} />
    </Section>
  ) : null;
  // Gateway vouches for the person's devices: computers show up with no scan. Only a removed phone acts.
  const connect = !computers.gateway
    ? <ConnectButton label="Connect a computer" icon="scan" primary onPress={() => router.push("/computers/connect")} />
    : computers.needsPairing ? <ConnectButton label="Set up this phone again" icon="keys" primary onPress={() => router.push("/computers/connect")} /> : null;
  // A tap opens Approve computer, where the person compares the code with the computer's screen.
  const waiting = computers.pending.length ? (
    <Section title="Waiting for approval" footer="Compare the code with the one on the computer, then approve it.">
      {computers.pending.map((device) => (
        <Row
          key={device.id}
          label={device.name}
          icon="computer"
          value="Approve"
          href={{ pathname: "/computers/connect", params: { approve: device.approval } }}
        />
      ))}
    </Section>
  ) : null;

  return (
    <Page onRefresh={() => void computers.refresh()}>
      {trustGateway}
      {confirm}
      {waiting}
      {empty ? <View style={styles.empty}>
        {computers.gateway ? <ConnectHeader title="No computer yet" icon="computer">
          {computers.needsPairing ? computers.error : "Sign in to Nexus on your computer with this account. It shows here, ready to follow and steer its sessions."}
        </ConnectHeader> : <ConnectHeader title="No computer paired" icon="computer">
          Connect Nexus on your computer to follow and steer its sessions from here.
        </ConnectHeader>}
        {connect}
      </View> : <>
        {loading || computers.computers.length ? <Section title="Your computers" footer="Turn on Remote control on a computer to start sessions, send messages and answer approvals. The computer must be awake and online. Touch and hold a computer to remove it from this list, or to remove and revoke it.">
          {loading ? <Row label="Loading computers…" accessory={<ActivityIndicator color={theme.muted} />} /> : null}
          {computers.computers.map((computer) => {
            const state = computerState(computer, computers.awake(computer));
            const actions = menu(computer, computer);
            // Its device link, once this phone opened one: online on the same network or through Nexus, asleep, or why not.
            const link = state === "off" ? undefined : computers.link(computer.computerId);
            const linkDetail = link && link.kind !== "direct" && link.kind !== "relay" && link.kind !== "connecting" ? linkStateText(link, computer.name) : undefined;
            return <RowMenu key={computer.computerId} title={computer.name} actions={actions}>{(onLongPress) => <Row
              label={computer.name}
              icon="computer"
              value={link ? linkStateWords(link) : STATE_WORDS[state]}
              detail={linkDetail ?? STATE_DETAIL[link?.kind === "direct" || link?.kind === "relay" ? "online" : state]}
              accessory={removing === computer.computerId ? <ActivityIndicator color={theme.muted} /> : undefined}
              // Back to the chat under Settings, its composer now on this computer: a push would stack a second composer in the sheet.
              chevron
              onPress={() => { haptic("tap"); router.dismissTo({ pathname: "/session/[id]", params: { id: "new", computer: computer.computerId } }); }}
              onLongPress={onLongPress}
              accessibilityActions={actions.map((action) => ({ name: action.key, label: action.label }))}
              onAccessibilityAction={({ nativeEvent }) => actions.find((action) => action.key === nativeEvent.actionName)?.onPress()}
            />}</RowMenu>;
          })}
        </Section> : null}
        {issues}
        {computers.error && !computers.needsPairing ? <Footnote>{computers.error}</Footnote> : null}
        {connect}
      </>}
      <Footnote>Your files and coding tools stay on the computer. Your phone reads synced history and sends encrypted instructions.</Footnote>
    </Page>
  );
}

const styles = StyleSheet.create({
  empty: { minHeight: 420, justifyContent: "center", gap: 20, width: "100%", maxWidth: 380, alignSelf: "center" },
});
