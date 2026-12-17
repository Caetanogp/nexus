import { CoreError, type CoreClient, type E2eDevice } from "@nexus/kit";
import type { ComputerPresence, ComputerScope } from "@nexus/kit/computer-types";
import { unconfirmedApprover } from "@nexus/kit/device-trust";
import type { DeviceKey } from "@nexus/kit/e2e";
import { checkComputerPresence, parseComputerRequestEnvelope, readComputerBranchList, readComputerSelection, readExecutionOrigin, readServedPresence } from "@nexus/kit/computer-sessions";
import { holderKind, revokeWith, thisDevice, webCryptoSigner } from "@nexus/kit/pairing";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { AppState } from "react-native";
import { useAuth, useCore } from "./auth";
import { ensurePhoneDevice } from "./code-reader";
import { computerSession, type ComputerSession, type ComputerSaved } from "./computer-session";
import { computerJournal } from "./computer-journal";
import { computersNotFound } from "./computer-reasons";
import { computerIssue, type ComputerIssue } from "./computer-status";
import { failureCause, PairingError, type FailureCause } from "./connection-errors";
import { pendingApprovals, type PendingApproval } from "./pending-approvals";
import { connectionSignal, RECONNECT_MS } from "./reconnect";
import { forgetDevices, keepComputers, readDevices, verifiedComputer } from "./remote-cache";
import { shownError } from "./shown-error";
import { gatewayListWaits, trustGatewayHere } from "./trust-pin";
import type { ComputerLinks } from "./computer-links";
import { computerLinks, useComputerLink, useComputerLinks, useLinksVersion } from "./use-computer-links";
import { phoneIdentity } from "./server-identity";
import { remoteControlOn } from "./remote-control-consent-store";
import { COMPUTERS_REFRESH_MS, refreshWhileVisible } from "./visible-refresh";

/**
 * This phone as a sender to the person's computers. When Gateway vouches for the person's devices (`trust`
 * `gateway`), the phone registers here if it has not yet, and needs no scan, code or approval.
 */
export async function computerAccount(core: CoreClient, gateway: string) {
  const signal = connectionSignal();
  const [me, phone] = await Promise.all([core.me(signal), ensurePhoneDevice(core)]);
  const { list: directory, trust, holder } = phone;
  if (!me.user?.id) throw new PairingError("Sign in with your personal account to connect a computer.");
  if (trust === "gateway" && phone.self?.state === "revoked") throw new PairingError("This phone was removed from your devices. Set it up again to connect your computers.", trust);
  if (!holder) throw new PairingError("Scan Connect phone in Nexus on your computer first.");
  const device = thisDevice(directory.devices, holder);
  if (!device || device.state !== "trusted") throw new PairingError("This phone needs approval from a trusted computer.");
  const scope: ComputerScope = { gateway: gateway.replace(/\/+$/, ""), tenantId: me.tenant.id, personId: me.user.id };
  return { scope, sender: { deviceId: device.id, holder, trust }, devices: directory.devices, trust };
}
/**
 * Remove and revoke: takes a computer out of the person's devices by revoking its device, signed by this phone's key. Its copies go, it gets
 * no new key and stops syncing to this account until it is set up again. Never this phone itself.
 */
export async function removeComputer(core: CoreClient, gateway: string, runnerDeviceId: string): Promise<void> {
  const { sender, devices } = await computerAccount(core, gateway);
  const device = devices.find((entry) => entry.id === runnerDeviceId);
  if (runnerDeviceId === sender.deviceId || !device || holderKind(device) !== "device") throw new Error("This computer is not one of your devices.");
  if (device.state === "revoked") return;
  try {
    await revokeWith(core, sender.deviceId, webCryptoSigner(sender.holder), runnerDeviceId);
  } finally {
    forgetDevices(core);
  }
}

type Account = Awaited<ReturnType<typeof computerAccount>>;

/**
 * Reads `GET /v1/computers` and verifies each listed computer as this phone (`checkComputerPresence`). The verified
 * ones and Gateway's clock are kept (`remote-cache.ts`) for the device links.
 */
export async function verifyComputers(core: CoreClient, account: Account, signal?: AbortSignal) {
  const list = await core.computers(signal);
  const checked = await Promise.all(list.computers.map(async (presence) => {
    const result = await checkComputerPresence({ presence, scope: account.scope, reader: account.sender, devices: account.devices });
    return "presence" in result ? result.presence : computerIssue(presence, result.problem);
  }));
  const computers = checked.filter((c): c is ComputerPresence => !("problem" in c));
  const issues = checked.filter((c): c is ComputerIssue => "problem" in c);
  keepComputers(core, computers, list.serverTime);
  return { computers, issues, serverTime: list.serverTime };
}

/**
 * The computer as this phone last verified it; read and verified now when it was not. A computer that does not
 * verify against the kept devices list is tried once more with a fresh one: its device may be new here.
 */
export async function verifiedPresence(core: CoreClient, account: Account, computerId: string): Promise<ComputerPresence | undefined> {
  const kept = verifiedComputer(core, computerId);
  if (kept) return kept;
  const read = await verifyComputers(core, account);
  const found = read.computers.find((computer) => computer.computerId === computerId);
  if (found || !read.issues.some((issue) => issue.computerId === computerId)) return found;
  const devices = await readDevices(core, { fresh: true });
  const again = await verifyComputers(core, { ...account, devices: devices.devices });
  return again.computers.find((computer) => computer.computerId === computerId);
}

/** Online: a live link, or Gateway lists the computer's link host; or, for a computer that does not speak the link, a fresh presence. */
export function computerOnline(computer: ComputerPresence, links: ComputerLinks | undefined, gatewayTime: number): boolean {
  return !!links?.online(computer.computerId) || computer.expiresAt > gatewayTime;
}

/** The Gateways that answered Remove from list with no such route, this run of the app. */
const noListRemoval = new Set<string>();

/** Whether Remove from list shows for this Gateway: until it answers that it has no such route. */
export function listRemovalAvailable(gateway: string | undefined): boolean {
  return !!gateway && !noListRemoval.has(gateway);
}

/**
 * Takes an offline computer off the person's list and keeps its device: it keeps syncing, and its next presence lists
 * it again. `online`: Gateway refused, the computer is online. `unsupported`: an older Gateway with no such route; the
 * option hides for it from now on. A computer gone already counts as removed.
 */
export async function removeFromList(core: CoreClient, gateway: string, computerId: string): Promise<"removed" | "online" | "unsupported"> {
  try {
    await core.removeComputerFromList(computerId);
    return "removed";
  } catch (e) {
    if (!(e instanceof CoreError)) throw e;
    if (e.code === "computer_not_found") return "removed";
    if (e.code === "computer_online") return "online";
    // No route: 404 (or 405) in the router's own shape; the open build answers 501.
    if (e.status === 404 || e.status === 405 || e.status === 501) {
      noListRemoval.add(gateway);
      return "unsupported";
    }
    throw e;
  }
}

/** The device that approved this phone, as the devices list names it: Remove warns more for it. */
export function phoneApprover(devices: E2eDevice[], holder: DeviceKey): string | undefined {
  return thisDevice(devices, holder)?.approvedBy ?? undefined;
}

export function useComputers({ poll = false }: { poll?: boolean } = {}) {
  const core = useCore();
  const { gateway } = useAuth();
  const links = useComputerLinks();
  const owner = useMemo(() => ({}), [core, gateway]);
  const current = useRef(owner);
  const reading = useRef<object | undefined>(undefined);
  current.current = owner;
  // `gateway`: Gateway vouches for the person's devices, so the computers come from presence alone. `issues`: the
  // computers Gateway lists that do not verify here, with why: none vanishes without a word. `approver`: the device
  // that approved this phone, while the person has not confirmed it here; until then no computer is trusted.
  const [state, setState] = useState<{ owner: object; computers: ComputerPresence[]; issues: ComputerIssue[]; pending: PendingApproval[]; serverTime: number; at: number; error?: string; needsPairing?: boolean; gateway?: boolean; approver?: E2eDevice; approvedBy?: string }>({ owner, computers: [], issues: [], pending: [], serverTime: 0, at: 0 });
  // Gateway offers to trust every device the person signs in on, and this phone keeps approvals until they opt in here.
  const [waits, setWaits] = useState(false);
  const refresh = useCallback(async () => {
    if (!gateway || reading.current === owner) return;
    reading.current = owner;
    try {
      const account = await computerAccount(core, gateway).catch((e: unknown) => {
        if (e instanceof PairingError && remoteControlOn()) return undefined;
        throw e;
      });
      if (!account) {
        // Not trusted yet, over Gateway's session server: the computers as Gateway lists them, with nothing to approve.
        const listed = await servedComputers(core, gateway);
        if (current.current === owner) setState({ owner, computers: listed.computers, issues: listed.issues, pending: [], serverTime: listed.serverTime, at: Date.now() });
        return;
      }
      const trusts = account.trust === "gateway";
      const { sender } = account;
      // The computers waiting for this phone's approval come from the same directory read.
      const [pending, approver] = await Promise.all([
        pendingApprovals(account.devices, sender.holder, Date.now(), account.trust),
        unconfirmedApprover(account.devices, { deviceId: sender.deviceId, ...sender.holder, holder: sender.holder, trust: account.trust }).catch(() => undefined),
      ]);
      const approvedBy = phoneApprover(account.devices, sender.holder);
      if (current.current === owner) setState((s) => ({ ...(s.owner === owner ? s : { owner, computers: [], issues: [], serverTime: 0, at: 0 }), pending, gateway: trusts, approver, approvedBy }));
      // Which computers have a live link host: read with the list, never in the background.
      // An older Gateway has no such route: then no computer speaks the link through it.
      const [listed, connected] = await Promise.all([
        verifyComputers(core, account),
        core.connectedComputers().then((answer) => answer.computers.map((entry) => entry.computerId), () => []),
      ]);
      links?.noteConnected(connected);
      if (current.current !== owner) return;
      setState({ owner, computers: listed.computers, issues: listed.issues, pending, serverTime: listed.serverTime, at: Date.now(), gateway: trusts, approver, approvedBy });
    } catch (e) { if (current.current !== owner) return; setState((s) => ({ ...(s.owner === owner ? s : { owner, computers: [], issues: [], pending: [], serverTime: 0, at: 0 }), ...(e instanceof PairingError ? { pending: [], issues: [], gateway: e.trust === "gateway", approver: undefined, approvedBy: undefined } : {}), needsPairing: e instanceof PairingError, error: computersNotFound(e) ?? (e instanceof CoreError ? shownError(e) : e instanceof Error ? e.message : String(e)) })); }
    finally {
      if (reading.current === owner) reading.current = undefined;
      if (current.current === owner) setWaits(gatewayListWaits());
    }
  }, [core, gateway, owner, links]);
  // Read on focus and on each return to the foreground. With `poll` (the Computers screen), also every 30 seconds while
  // it shows and the app is active, so a computer that comes or goes shows without a pull. Never in the background.
  useFocusEffect(useCallback(() => refreshWhileVisible(() => void refresh(), AppState, poll ? COMPUTERS_REFRESH_MS : undefined), [refresh, poll]));
  // A link opening or closing, or a new connected list, changes who is online.
  useLinksVersion(links);
  const visible = state.owner === owner ? state : { owner, computers: [], issues: [], pending: [], serverTime: 0, at: 0, error: undefined, needsPairing: false, gateway: undefined, approver: undefined, approvedBy: undefined };
  // Gateway's clock now: its last answer's time, plus the time since.
  const now = () => visible.serverTime + (Date.now() - visible.at);
  const online = (computer: ComputerPresence) => computerOnline(computer, links, now());
  return {
    ...visible,
    refresh,
    gatewayWaits: waits,
    /** The computer's device link as the screens name it, once this phone opened one (`computer-links.ts`). */
    link: (computerId: string) => links?.state(computerId),
    /** The person chose, on this phone, to trust Gateway's device list. */
    trustGateway: () => {
      trustGatewayHere();
      setWaits(false);
      void refresh();
    },
    awake: (computer: ComputerPresence) => computer.enabled && online(computer),
    // Not online: Remove from list can take it off. Before the first read, or with no presence known, it reads as online.
    offline: (computer: { computerId?: string; expiresAt?: number }) => visible.at > 0 && computer.expiresAt !== undefined
      && !(computer.computerId && links?.online(computer.computerId)) && computer.expiresAt <= now(),
  };
}
function parseSaved(value: unknown): ComputerSaved | undefined {
  if (!value || typeof value !== "object" || !("draft" in value) || typeof value.draft !== "string") return;
  const saved: ComputerSaved = { draft: value.draft };
  if ("projectId" in value && value.projectId !== undefined) { if (typeof value.projectId !== "string") return; saved.projectId = value.projectId; }
  if ("branches" in value && value.branches !== undefined) saved.branches = readComputerBranchList(value.branches);
  if ("baseBranch" in value && value.baseBranch !== undefined) {
    if (typeof value.baseBranch !== "string" || !value.baseBranch || value.baseBranch.length > 256 || value.baseBranch.startsWith("-") || /\s/.test(value.baseBranch)) return;
    saved.baseBranch = value.baseBranch;
  }
  if ("selection" in value && value.selection !== undefined) saved.selection = readComputerSelection(value.selection);
  if ("edit" in value && value.edit !== undefined) {
    if (!value.edit || typeof value.edit !== "object") return;
    const parsed = readComputerSelection({ ...value.edit, via: "nexus", payer: "gateway" });
    saved.edit = { model: parsed.model, effort: parsed.effort };
  }
  if ("editDirty" in value && value.editDirty !== undefined) { if (typeof value.editDirty !== "boolean") return; saved.editDirty = value.editDirty; }
  let created: ComputerSaved["created"];
  if ("created" in value && value.created !== undefined) {
    const held = value.created;
    if (!held || typeof held !== "object" || !("threadId" in held) || typeof held.threadId !== "string" || !/^[0-9a-f-]{36}$/.test(held.threadId) || !("origin" in held)) return;
    created = { threadId: held.threadId, origin: readExecutionOrigin(held.origin) };
  }
  if (!("pending" in value) || value.pending === undefined) return { ...saved, created };
  const pending = value.pending;
  if (!pending || typeof pending !== "object" || !("kind" in pending) || !("envelope" in pending) || (pending.kind !== "describeProjects" && pending.kind !== "describeBranches" && pending.kind !== "describeHandoff" && pending.kind !== "startSession" && pending.kind !== "describeSession" && pending.kind !== "updateSession" && pending.kind !== "readSessionChanges" && pending.kind !== "compactSession")) return;
  if (created) return;
  return { ...saved, pending: { kind: pending.kind, envelope: parseComputerRequestEnvelope(pending.envelope) } };
}
/**
 * This phone as a sender over Gateway's session server, trusted or not: Gateway checks its device on the socket, and
 * the computer checks each request. A revoked phone is refused.
 */
async function servedAccount(core: CoreClient, gateway: string) {
  const [me, device] = await Promise.all([core.me(connectionSignal()), phoneIdentity(core)]);
  if (!me.user?.id) throw new PairingError("Sign in with your personal account to connect a computer.");
  const scope: ComputerScope = { gateway: gateway.replace(/\/+$/, ""), tenantId: me.tenant.id, personId: me.user.id };
  return { scope, sender: { deviceId: device.deviceId, holder: device.holder } };
}
/** The computers Gateway lists, read for a phone that sends over the session server (`readServedPresence`). */
export async function servedComputers(core: CoreClient, gateway: string, signal?: AbortSignal) {
  const [{ scope }, list] = await Promise.all([servedAccount(core, gateway), core.computers(signal)]);
  const computers: ComputerPresence[] = [];
  const issues: ComputerIssue[] = [];
  for (const presence of list.computers) {
    const read = readServedPresence(presence, scope);
    if ("presence" in read) computers.push(read.presence);
    else issues.push(computerIssue(presence, read.problem));
  }
  // Not kept with the verified computers: a device link takes its peer from those.
  return { computers, issues, serverTime: list.serverTime };
}
async function acquire(core: CoreClient, gateway: string, computerId: string, threadId?: string) {
  // A phone that is not trusted yet steers over the session server only: its mailbox and device links still refuse it.
  const account = await computerAccount(core, gateway).catch((e: unknown) => {
    if (e instanceof PairingError && remoteControlOn()) return servedAccount(core, gateway);
    throw e;
  });
  const journal = computerJournal(`${JSON.stringify(account.scope)}:${computerId}${threadId ? `:session:${threadId}` : ""}`, account.sender.deviceId, account.sender.holder, parseSaved);
  return computerSession({ core, scope: account.scope, computerId, threadId, sender: account.sender, journal, links: computerLinks(core, gateway) });
}
export function useComputerSession(computerId: string, threadId?: string) {
  const core = useCore();
  const { gateway } = useAuth();
  // The screen keeps the computer's device link open while it shows.
  useComputerLink(computerId || undefined);
  const owner = useMemo(() => ({}), [core, gateway, computerId, threadId]);
  const [held, setHeld] = useState<{ owner: object; session: ComputerSession }>();
  const session = held?.owner === owner ? held.session : undefined;
  const [failure, setFailure] = useState<{ owner: object; message: string; cause: FailureCause }>();
  useEffect(() => {
    let active = true;
    let resolved = false;
    let running = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const attempt = async () => {
      if (!active || resolved || running || !gateway || !computerId || AppState.currentState !== "active") return;
      running = true;
      try {
        const session = await acquire(core, gateway, computerId, threadId);
        if (!active) return;
        resolved = true;
        setFailure(undefined);
        setHeld({ owner, session });
      } catch (e) {
        // Gateway's words that send the person to pay become a fact (`shown-error.ts`); the app's own words stay.
        if (active) setFailure({ owner, message: e instanceof CoreError ? shownError(e) : e instanceof Error ? e.message : String(e), cause: failureCause(e) });
      } finally {
        running = false;
        if (active && !resolved && AppState.currentState === "active") timer = setTimeout(() => void attempt(), RECONNECT_MS);
      }
    };
    void attempt();
    const subscription = AppState.addEventListener("change", (state) => { clearTimeout(timer); if (state === "active") void attempt(); });
    return () => { active = false; clearTimeout(timer); subscription.remove(); };
  }, [core, gateway, computerId, threadId, owner]);
  useFocusEffect(useCallback(() => {
    const activate = (active: boolean) => {
      session?.setActive(active);
      if (active && threadId && session?.snapshot().settings && !session.snapshot().pending) void session.describe();
    };
    activate(AppState.currentState === "active");
    const subscription = AppState.addEventListener("change", (state) => activate(state === "active"));
    return () => { subscription.remove(); session?.setActive(false); };
  }, [session, threadId]));
  const current = failure?.owner === owner ? failure : undefined;
  return { session, error: current?.message, cause: current?.cause };
}
export function useComputerState(session: ComputerSession) { return useSyncExternalStore(session.subscribe, session.snapshot, session.snapshot); }

const emptyState = { draft: "", computers: [], projects: [], agents: [], loaded: false, preparing: false } satisfies ReturnType<ComputerSession["snapshot"]>;
const emptySubscribe = () => () => {};
const emptySnapshot = () => emptyState;
export function useOptionalComputerState(session?: ComputerSession) { return useSyncExternalStore(session?.subscribe ?? emptySubscribe, session?.snapshot ?? emptySnapshot, session?.snapshot ?? emptySnapshot); }
