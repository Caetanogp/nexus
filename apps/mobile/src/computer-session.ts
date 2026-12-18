import { CoreError, type CoreClient, type E2eDevice } from "@nexus/kit";
import type { DeviceTrustMode } from "@nexus/kit/device-trust";
import type { DeviceKey } from "@nexus/kit/e2e";
import type { ComputerAgent, ComputerAgentChoices, ComputerBranchList, ComputerEffort, ComputerHandoffChoices, ComputerOperation, ComputerPresence, ComputerProjectChoice, ComputerResult, ComputerScope, ComputerSelection, ComputerSessionChanges, ComputerSessionSettings, ExecutionOrigin } from "@nexus/kit/computer-types";
import { checkComputerPresence, type ComputerProblem, computerRequestPayload, isComputerEffort, readLinkComputerReply, readServedPresence } from "@nexus/kit/computer-sessions";
import { LinkReplyError } from "@nexus/kit/link/device-link";
import { thisDevice } from "@nexus/kit/pairing";
import type { ComputerLinks } from "./computer-links";
import { GATEWAY_TOO_OLD, gatewayLacksRoute } from "./computer-reasons";
import { computerIssue, issueText } from "./computer-status";
import { connectionSignal, RECONNECT_MS } from "./reconnect";
import { keepComputers, readDevices } from "./remote-cache";
import { shownError } from "./shown-error";
import { phoneTrustMode } from "./trust-pin";

export interface ComputerSaved {
  draft: string;
  projectId?: string;
  branches?: ComputerBranchList;
  baseBranch?: string;
  selection?: ComputerSelection;
  edit?: { model: string | null; effort: ComputerEffort | null };
  editDirty?: boolean;
  created?: { threadId: string; origin: ExecutionOrigin };
}
export interface ComputerJournal {
  load(): Promise<ComputerSaved | undefined>;
  save(value: ComputerSaved): Promise<void>;
  remove(): Promise<void>;
}
/** How long a session started from the phone may wait for its first synced key before the composer explains why. */
export const CREATED_WAIT_MS = 30_000;
/** A paired computer as the composer names it: `off` is awake with Remote control turned off. */
export type ComputerReach = "awake" | "off" | "offline";
export interface ComputerState {
  draft: string;
  computers: ComputerPresence[];
  projects: ComputerProjectChoice[];
  branches?: ComputerBranchList;
  baseBranch?: string;
  handoff?: ComputerHandoffChoices;
  agents: ComputerAgentChoices[];
  selection?: ComputerSelection;
  settings?: ComputerSessionSettings;
  changes?: ComputerSessionChanges;
  edit?: { model: string | null; effort: ComputerEffort | null };
  editDirty?: boolean;
  /** The person chose the edit's level in the effort picker. Not saved: after a restart, a level set on the computer is kept until chosen again. */
  effortPicked?: boolean;
  /** The same for the new session's selection. */
  selectionEffortPicked?: boolean;
  projectId?: string;
  error?: string;
  notice?: string;
  /** Gateway lists this computer, but it does not verify here: why (`computer-status.ts`). */
  problem?: ComputerProblem;
  /** `stalled`: no synced key after {@link CREATED_WAIT_MS}; the computer may not sync this session. */
  created?: { threadId: string; origin: ExecutionOrigin; ready: boolean; stalled?: boolean };
  loaded: boolean;
  /** The saved draft did not open. The composer stays locked until the person discards it. */
  unreadable?: boolean;
  preparing: boolean;
}

/** Over the session server, an "off" presence is read again at most this often, and by the timer at most OFF_READS times. */
const OFF_READ_MS = 3000;
const OFF_READS = 20;

/**
 * A computer's projects and a session's settings, asked over the device link to the computer. Reconnection refreshes
 * descriptors without replaying actions.
 */
export class ComputerSession {
  private state: ComputerState = { draft: "", computers: [], projects: [], agents: [], loaded: false, preparing: false };
  private listeners = new Set<() => void>();
  private active = false;
  private timer?: ReturnType<typeof setTimeout>;
  private checking = false;
  /** A link change came during a check, which may have read the state before it: check once more after. */
  private checkAgain = false;
  private poll?: AbortController;
  private submitting = false;
  private directory: E2eDevice[] = [];
  /** The mode this phone follows for `directory` (`phoneTrustMode`). */
  private trust: DeviceTrustMode = "approvals";
  private serverTime = 0;
  private checkedAt = 0;
  private generation = 0;
  private ackUntil = 0;
  private ackReads = 0;
  private observedModel?: string | null;
  private refreshModel = false;
  private modelReadAfter = 0;
  private needsDescription = true;
  private createdSince = 0;
  /** Stops hearing the computer's link status. */
  private unlink?: () => void;
  constructor(private readonly options: { core: CoreClient; scope: ComputerScope; computerId: string; threadId?: string; sender: { deviceId: string; holder: DeviceKey }; journal: ComputerJournal; links?: ComputerLinks }) {}
  /** A live device link to this computer: requests go over it, and nothing is polled. */
  private linked() { return !!this.options.links?.live(this.options.computerId); }
  /**
   * Gateway's session server carries this computer's requests. Gateway checks this phone's device on its socket and the
   * computer checks each request, so the phone need not be trusted. A direct link still needs it.
   */
  private served() { return !!this.options.links?.carried?.(this.options.computerId); }
  /**
   * The held presence may be out of date: a link just went live (the computer may have restarted or toggled Remote
   * control, which gives it a new generation), or the computer refused a request. One read of `GET /v1/computers` per
   * such event; nothing is polled.
   */
  private presenceStale = true;
  /** Reads of an "off" presence over the session server since it was last on: the fallback timer stops at {@link OFF_READS}. */
  private offReads = 0;
  /**
   * Over Gateway's session server, the held presence says Remote control is off. The computer may have turned it on
   * since: it publishes a new presence, and the session server gives no hello to say so.
   */
  private servedOff() {
    const held = this.state.computers.find((each) => each.computerId === this.options.computerId);
    return !!held && this.served() && this.reach(held) === "off";
  }
  /** Whether the presence must be read before going on: no link, nothing held yet, or held presence out of date. */
  private needsPresence() {
    const held = this.state.computers.find((each) => each.computerId === this.options.computerId);
    if (!this.linked() || !held || (!this.served() && !this.directory.length) || this.presenceStale) return true;
    // An "off" presence is read again on a change from the session server, and by the fallback timer, at most every
    // OFF_READ_MS.
    if (this.servedOff()) return Date.now() - this.checkedAt >= OFF_READ_MS;
    // The computer's hello names its generation: a different one means a new presence on Gateway.
    const hello = this.options.links?.hello(this.options.computerId);
    return !!hello && hello.generation !== held.generation;
  }
  get computerId() { return this.options.computerId; }
  snapshot = (): ComputerState => this.state;
  subscribe = (fn: () => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  private update(change: Partial<ComputerState>) { this.state = { ...this.state, ...change }; for (const fn of this.listeners) fn(); }
  private persist() { return this.options.journal.save({ draft: this.state.draft, projectId: this.state.projectId, branches: this.state.branches, baseBranch: this.state.baseBranch, selection: this.state.selection, edit: this.state.edit, editDirty: this.state.editDirty, ...(this.state.created ? { created: { threadId: this.state.created.threadId, origin: this.state.created.origin } } : {}) }); }
  async restore() {
    try {
      const saved = await this.options.journal.load();
      if (saved?.created) this.createdSince = Date.now();
      this.update({ ...(saved ? { draft: saved.draft, projectId: saved.projectId, branches: saved.branches, baseBranch: saved.baseBranch, selection: saved.selection, edit: saved.edit, editDirty: saved.editDirty ?? !!saved.edit, created: saved.created ? { ...saved.created, ready: false } : undefined } : {}), loaded: true });
    } catch (e) { this.update({ loaded: false, unreadable: true, error: `Couldn't open the saved draft: ${message(e)}` }); }
  }
  /** Removes a saved draft that does not open, and unlocks the composer. The person chooses this; it is never automatic. */
  async discardSaved() {
    if (!this.state.unreadable) return;
    try {
      await this.options.journal.remove();
      this.update({ loaded: true, unreadable: false, error: undefined, notice: undefined, draft: "", created: undefined });
    } catch (e) { this.update({ error: `Couldn't discard the saved draft: ${message(e)}` }); }
  }
  setDraft(draft: string) { if (!this.state.loaded || this.submitting || this.state.created) return; this.update({ draft }); void this.persist().catch((e) => this.update({ error: `Draft couldn't be saved: ${message(e)}` })); }
  selectProject(projectId: string) {
    if (this.submitting || this.state.created) return;
    const project = this.state.projects.find((p) => p.id === projectId);
    const changed = projectId !== this.state.projectId;
    this.update({ projectId, ...(changed ? { branches: undefined, baseBranch: undefined } : {}),
      selection: project ? projectSelection(project, this.state.agents) : undefined, selectionEffortPicked: false, error: undefined, notice: undefined });
    this.saveDraft();
  }
  selectBaseBranch(name?: string) {
    if (this.submitting || this.state.created) return;
    const project = this.state.projects.find((entry) => entry.id === this.state.projectId);
    if (name && !availableBranches(this.state, project)?.includes(name)) return;
    this.update({ baseBranch: name, error: undefined, notice: undefined });
    this.saveDraft();
  }
  async describeBranches() {
    const project = this.state.projects.find((entry) => entry.id === this.state.projectId);
    if (!project || this.options.threadId) return;
    await this.submit({ kind: "describeBranches", projectId: project.id, revision: project.revision });
  }
  select(selection: ComputerSelection, pickedEffort = false) {
    if (this.submitting || this.state.created) return;
    this.update({ selection, selectionEffortPicked: stillPicked(this.state.selection?.effort, selection.effort, this.state.selectionEffortPicked, pickedEffort), error: undefined, notice: undefined });
    this.saveDraft();
  }
  edit(settings: { model: string | null; effort: ComputerEffort | null }, pickedEffort = false) {
    if (this.submitting) return;
    this.update({ edit: settings, editDirty: true, effortPicked: stillPicked(this.state.edit?.effort, settings.effort, this.state.effortPicked, pickedEffort), error: undefined, notice: undefined });
    this.saveDraft();
  }
  /** Synced metadata only invalidates a descriptor; the execution computer still supplies every choice and label. */
  observeModel(model: string | null | undefined) {
    if (model === undefined || !this.options.threadId || model === this.observedModel) return;
    this.observedModel = model;
    this.refreshModel = !!(this.state.settings || this.submitting) && model !== this.state.settings?.model;
    if (this.refreshModel) this.schedule();
  }
  private saveDraft() { void this.persist().catch((e) => this.update({ error: `Choices couldn't be saved: ${message(e)}` })); }
  now() { return this.serverTime ? this.serverTime + (Date.now() - this.checkedAt) : Date.now(); }
  awake(computer: ComputerPresence) { return this.reach(computer) === "awake"; }
  /**
   * Offline and Remote control off are different fixes, so the composer names them apart. Online is a live link or
   * Gateway listing the computer's link host, never the presence's expiry. The signed presence still says who the
   * computer is and whether Remote control is on.
   */
  reach(computer: ComputerPresence): ComputerReach {
    const online = !!this.options.links?.online(computer.computerId);
    return !online ? "offline" : computer.enabled ? "awake" : "off";
  }
  setActive(active: boolean) {
    this.active = active;
    this.offReads = 0;
    clearTimeout(this.timer);
    if (!active) this.poll?.abort();
    this.unlink?.();
    this.unlink = undefined;
    // The link coming up or going away is a reason to check now: describe over it, or say the computer is offline.
    if (active && this.options.links) {
      let live = this.linked();
      this.unlink = this.options.links.subscribe(this.options.computerId, () => {
        // A link that just went live may be to a computer that restarted: read its presence once.
        if (!live && this.linked()) this.presenceStale = true;
        // A link that dropped: what the computer said may be out of date by the time it is back.
        if (live && !this.linked()) this.needsDescription = true;
        live = this.linked();
        if (this.active) void this.check();
      });
    }
    if (active) void this.check();
  }
  private schedule() {
    clearTimeout(this.timer);
    if (!this.active) return;
    // On a live link nothing is polled: requests answer on it, and its status change checks again. Only a session
    // started from here waits for its first history on Gateway.
    // A saved settings change is read back a few times over the link (no Gateway request).
    if (this.linked() && !(this.state.created && !this.state.created.ready && !this.state.created.stalled)
      && !(this.state.settings?.pending && this.ackReads < 5 && Date.now() < this.ackUntil) && !this.refreshModel
      && !(this.servedOff() && this.offReads < OFF_READS)) return;
    let delay = 15_000;
    const computer = this.state.computers.find((each) => each.computerId === this.options.computerId);
    if (!computer || !this.awake(computer) || this.state.error) delay = RECONNECT_MS;
    // A stalled start keeps checking at the normal pace: it opens on its own if the history arrives later.
    if (this.state.created && !this.state.created.ready && !this.state.created.stalled) delay = 2000;
    else if (this.state.settings?.pending && this.ackReads < 5 && Date.now() < this.ackUntil) delay = 5000;
    else if (this.refreshModel) delay = Math.max(2000, this.modelReadAfter - Date.now());
    else if (this.linked() && this.servedOff()) delay = OFF_READ_MS;
    this.timer = setTimeout(() => void this.check(), delay);
  }
  async refresh(signal?: AbortSignal) {
    if (this.served()) { await this.refreshServed(signal); return; }
    const { core, scope, sender } = this.options;
    const readSignal = connectionSignal(signal);
    // The devices list is kept (`remote-cache.ts`): read again only when it is old or this computer does not verify.
    const [listed, kept] = await Promise.all([core.computers(readSignal), readDevices(core, { signal: readSignal })]);
    let directory = kept;
    const mine = listed.computers.find((each) => each.computerId === this.options.computerId);
    if (mine && !directory.devices.some((device) => device.id === mine.runnerDeviceId)) directory = await readDevices(core, { fresh: true, signal: readSignal });
    const self = thisDevice(directory.devices, sender.holder);
    if (!self || self.id !== sender.deviceId || self.state !== "trusted") throw new Error("This phone must be paired with a trusted computer first.");
    // The mode of the list just read: with `gateway`, a computer Gateway lists as trusted is trusted.
    const trust = phoneTrustMode(directory);
    const computers: ComputerPresence[] = [];
    let problem: ComputerProblem | undefined;
    for (const presence of listed.computers) {
      // An unverified computer is never a destination. When it is this one, the composer says why.
      const checked = await checkComputerPresence({ presence, scope, reader: { ...sender, trust }, devices: directory.devices });
      if ("presence" in checked) computers.push(checked.presence);
      else if (computerIssue(presence, checked.problem).computerId === this.options.computerId) problem = checked.problem;
    }
    if (signal?.aborted) return;
    keepComputers(core, computers, listed.serverTime);
    this.directory = directory.devices;
    this.trust = trust;
    this.listed(computers, problem, listed.serverTime);
  }
  /**
   * The computers over Gateway's session server: read, not checked against this phone's trusted devices. They are not
   * kept with the verified computers, which a device link takes its peer from.
   */
  private async refreshServed(signal?: AbortSignal) {
    const { core, scope } = this.options;
    const listed = await core.computers(connectionSignal(signal));
    const computers: ComputerPresence[] = [];
    let problem: ComputerProblem | undefined;
    for (const presence of listed.computers) {
      const checked = readServedPresence(presence, scope);
      if ("presence" in checked) computers.push(checked.presence);
      else if (computerIssue(presence, checked.problem).computerId === this.options.computerId) problem = checked.problem;
    }
    if (signal?.aborted) return;
    this.listed(computers, problem, listed.serverTime);
  }
  private listed(computers: ComputerPresence[], problem: ComputerProblem | undefined, serverTime: number) {
    this.presenceStale = false;
    this.serverTime = serverTime;
    this.checkedAt = Date.now();
    this.update({ computers, problem: computers.some((each) => each.computerId === this.options.computerId) ? undefined : problem });
    this.offReads = this.servedOff() ? this.offReads + 1 : 0;
    const computer = computers.find((each) => each.computerId === this.options.computerId);
    if (!computer || !this.awake(computer)) this.needsDescription = true;
  }
  private async check() {
    if (this.checking) { this.checkAgain = true; return; }
    this.checking = true;
    this.checkAgain = false;
    const controller = new AbortController();
    this.poll = controller;
    const generation = this.generation;
    try {
      // On a live link, the computer and the devices read once are enough: nothing is read again per check.
      if (this.needsPresence()) await this.refresh(controller.signal);
      if (controller.signal.aborted || !this.active) return;
      if (this.state.created && !this.state.created.ready) {
        const created = this.state.created;
        const ready = await this.createdReady(created.threadId, controller.signal);
        if (controller.signal.aborted || !this.active) return;
        if (ready) this.update({ created: { ...created, ready: true }, notice: "Opening session…", error: undefined });
        else this.waitForHistory(created);
      }
      const computer = this.state.computers.find((each) => each.computerId === this.options.computerId);
      if (this.needsDescription && computer && this.awake(computer) && !this.submitting && !this.state.created && (!this.options.threadId || computer.capabilities.includes("settings"))) {
        await this.describe();
      } else if (this.refreshModel && !this.submitting && Date.now() >= this.modelReadAfter) {
        this.refreshModel = false;
        this.modelReadAfter = Date.now() + 5000;
        await this.describe();
      } else if (this.state.settings?.pending && this.ackReads < 5 && Date.now() < this.ackUntil) {
        this.ackReads++;
        await this.describe();
      }
      if (generation === this.generation) this.update({ error: undefined });
    } catch (e) { if (!controller.signal.aborted && generation === this.generation) { this.needsDescription = true; this.update({ error: message(e) }); } }
    finally {
      this.checking = false;
      if (this.checkAgain && this.active) { this.checkAgain = false; void this.check(); }
      else this.schedule();
    }
  }
  /**
   * Whether the session this phone started can open. Gateway's session server never seals a session: it is ready once
   * Gateway holds its row, and each change there checks again (`setActive`). On the sealed path, once its history and
   * key are synced.
   */
  private async createdReady(threadId: string, signal: AbortSignal): Promise<boolean> {
    if (this.served()) return this.options.links!.holds(this.options.computerId, threadId);
    try {
      const thread = await this.options.core.syncedThread(threadId);
      return Number.isSafeInteger(thread.lastSeq) && Number.isSafeInteger(thread.keyVersion) && thread.keyVersion !== null && thread.keyVersion > 0;
    } catch (e) {
      if (e instanceof CoreError && e.status === 404 && !signal.aborted) return false;
      throw e;
    }
  }
  /** Keeps waiting for the started session's history; past {@link CREATED_WAIT_MS} the composer explains and offers a way on. */
  private waitForHistory(created: NonNullable<ComputerState["created"]>) {
    if (created.stalled || Date.now() - this.createdSince < CREATED_WAIT_MS) {
      if (!created.stalled) this.update({ notice: "Session started on the computer. Waiting for its encrypted history…" });
      return;
    }
    this.update({ created: { ...created, stalled: true }, notice: "The computer hasn't synced this session yet. Sync may be off on that computer, or your organization keeps session content on the computer." });
  }
  /** After a stalled start: the composer unlocks for a new session. The started session stays on the computer. */
  startAnother() {
    if (!this.state.created?.stalled) return;
    this.update({ created: undefined, draft: "", notice: undefined, error: undefined });
    void this.persist().catch((e) => this.update({ error: message(e) }));
  }
  /** After a stalled start: opens the started session as it is. Returns its thread id. */
  openAnyway(): string | undefined {
    const created = this.state.created;
    if (!created?.stalled) return;
    this.update({ created: undefined, draft: "", notice: undefined, error: undefined });
    void this.persist().catch((e) => this.update({ error: message(e) }));
    return created.threadId;
  }
  async describe() { if (this.submitting) return; this.refreshModel = false; await this.submit(this.options.threadId ? { kind: "describeSession", threadId: this.options.threadId } : { kind: "describeProjects" }); }
  async readChanges() {
    if (this.options.threadId) await this.submit({ kind: "readSessionChanges", threadId: this.options.threadId });
  }
  async describeHandoff() {
    if (!this.options.threadId || this.state.created || this.submitting) return;
    this.update({ handoff: undefined });
    await this.submit({ kind: "describeHandoff", threadId: this.options.threadId });
  }
  async startHandoff(text: string, agent: ComputerAgent, selection: ComputerSelection) {
    const options = this.state.handoff;
    if (!options || options.threadId !== this.options.threadId || !text.trim()) return;
    const route = options.agents.find((entry) => entry.agent === agent)?.routes.find((entry) =>
      entry.state === "usable" && entry.via === selection.via && entry.payer === selection.payer);
    if (!route || selection.model !== route.defaultModel || selection.effort !== null) return;
    await this.submit({ kind: "startSession", projectId: options.project.id, revision: options.project.revision, text: text.trim(),
      selection, handoff: { sourceThreadId: options.threadId, agent } });
  }
  async compact() {
    const { settings } = this.state;
    if (!this.options.threadId || !settings || (settings.agent !== "claude" && settings.agent !== "codex") || settings.pending) return;
    await this.submit({ kind: "compactSession", threadId: this.options.threadId });
  }
  async apply() {
    const { settings, edit } = this.state;
    if (!this.options.threadId || !settings?.editable || settings.pending || !edit || !validSettings(settings.models, edit) || replacesComputerEffort(settings, edit, this.state.effortPicked)) return;
    await this.submit({ kind: "updateSession", threadId: this.options.threadId, revision: settings.revision, settings: edit });
  }
  async start() {
    const project = this.state.projects.find((p) => p.id === this.state.projectId);
    if (!project || !this.state.draft.trim() || this.options.threadId) return;
    if (this.state.selection && replacesProjectEffort(project, this.state.selection, this.state.selectionEffortPicked)) return;
    if (this.state.selection && !validSelection(project, this.state.agents, this.state.selection)) {
      this.update({ error: "These choices changed. Choose an available payment route and model before starting." }); return;
    }
    const { baseBranch } = this.state;
    if (baseBranch && !availableBranches(this.state, project)?.includes(baseBranch)) {
      this.update({ error: "Refresh branches on this computer before starting." });
      return;
    }
    await this.submit({ kind: "startSession", projectId: project.id, revision: project.revision, text: this.state.draft.trim(),
      ...(this.state.selection ? { selection: this.state.selection } : {}), ...(baseBranch ? { baseBranch } : {}) });
  }
  private async submit(operation: ComputerOperation) {
    if (this.state.created || this.submitting || !this.state.loaded) return;
    this.submitting = true;
    // Lock synchronously before the first await, including presence and directory reads.
    const generation = ++this.generation;
    this.update({ notice: "Checking computer…", error: undefined, preparing: true });
    try { await this.submitOnce(operation, generation); }
    catch (e) { this.update({ error: message(e), notice: undefined }); }
    finally { this.submitting = false; this.update({ preparing: false }); }
  }
  private async submitOnce(operation: ComputerOperation, generation: number) {
    if (this.needsPresence()) await this.refresh();
    const computer = this.state.computers.find((c) => c.computerId === this.options.computerId);
    // The computer's link is listed on Gateway or is opening on this network, but is not up yet: wait for it, briefly.
    const links = this.options.links;
    if (computer && links && !this.linked() && (links.listed(this.options.computerId) || links.status(this.options.computerId) === "connecting")) {
      this.update({ notice: "Connecting to the computer…" });
      await links.ready(this.options.computerId);
      if (generation !== this.generation) return;
    }
    const reach = computer ? this.reach(computer) : "offline";
    if (reach === "off") throw new Error(`Turn on Remote control on ${computer?.name ?? "this computer"}.`);
    if (!computer && this.state.problem) throw new Error(issueText(this.state.problem));
    if (!computer || reach !== "awake") throw new Error("Waiting for the computer. Reconnects automatically when Nexus is available.");
    if (!this.linked()) throw new Error(`${computer.name} is online, but this phone couldn't connect to it. Make sure both are on a network that reaches Nexus, then try again.`);
    if ((operation.kind === "describeSession" || operation.kind === "describeHandoff" || operation.kind === "compactSession" || operation.kind === "updateSession" || operation.kind === "startSession" && operation.selection) && !computer.capabilities.includes("settings")) throw new Error("Update Nexus on this computer to choose models and payment routes.");
    await this.overLink(computer, operation, generation);
  }
  /** After a start that waits for its history: checks the session again. */
  async retry() {
    if (this.state.created) await this.check();
  }
  /**
   * A request over the live device link, answered on the link. Nothing is stored on Gateway and nothing is polled. A
   * link that drops before the answer leaves a change uncertain; a read just fails, and can be asked again.
   */
  private async overLink(computer: ComputerPresence, operation: ComputerOperation, generation: number) {
    const links = this.options.links!;
    const now = this.now();
    const reads = operation.kind === "describeProjects" || operation.kind === "describeBranches" || operation.kind === "describeSession" || operation.kind === "describeHandoff" || operation.kind === "readSessionChanges";
    // The same change again after one was cut off keeps its id: the computer runs a request id at most once.
    const key = JSON.stringify(operation);
    const kept = !reads && this.cutOff?.key === key ? this.cutOff.id : undefined;
    const { id, runnerDeviceId, payload } = await computerRequestPayload({ scope: this.options.scope, computer, operation, sender: { ...this.options.sender, trust: this.trust }, devices: this.directory, now, expiresAt: now + (operation.kind === "startSession" ? 15_000 : 30_000), online: true, served: this.served(), ...(kept ? { id: kept } : {}) });
    if (generation !== this.generation) return;
    this.update({ notice: operation.kind === "startSession" ? "Starting on the computer…" : "Waiting for the computer…" });
    let reply: unknown;
    try {
      reply = await links.request(this.options.computerId, payload, { id });
    } catch (e) {
      if (generation !== this.generation) return;
      if (e instanceof LinkReplyError) {
        this.cutOff = undefined;
        // The computer would not take it, maybe because it changed (a restart, Remote control): read its presence again.
        if (e.code === "refused" || e.code === "unavailable") this.presenceStale = true;
        this.update({ notice: undefined, error: e.message });
      } else if (reads) { this.needsDescription = true; this.update({ notice: undefined, error: "Couldn't reach the computer. Try again." }); }
      else {
        this.cutOff = { key, id };
        this.update({ notice: "The connection to the computer dropped before it answered. The action may already have run. Check your history before trying again.", error: undefined });
      }
      return;
    }
    if (generation !== this.generation) return;
    this.cutOff = undefined;
    const result = readLinkComputerReply({ id, computerId: this.options.computerId, runnerDeviceId, senderDeviceId: this.options.sender.deviceId }, reply);
    // A refusal may mean the computer changed since its presence was read (a new generation): read it once more.
    if (result.kind === "refused") this.presenceStale = true;
    this.update({ notice: undefined });
    await this.applyResult(operation.kind, result);
    if (this.presenceStale && this.active) setTimeout(() => void this.check(), 0);
  }
  /** A change whose answer never came on the link: the same change again reuses its id. */
  private cutOff?: { key: string; id: string };
  /** A computer's result, answered on the link. */
  private async applyResult(kind: ComputerOperation["kind"], result: ComputerResult) {
    if (kind === "readSessionChanges" && result.kind !== "sessionChanges" && result.kind !== "refused" && result.kind !== "uncertain") {
      throw new Error("The computer did not reply with recorded changes.");
    }
    switch (result.kind) {
      case "projects":
      case "choicesChanged": {
        this.needsDescription = false;
        if (result.kind === "choicesChanged" && this.options.threadId && this.state.handoff) {
          this.update({ handoff: undefined, error: "The project or payment choices changed. Load available agents again.", notice: undefined });
          break;
        }
        const selected = this.state.projectId ? result.projects.find((p) => p.id === this.state.projectId) : result.projects[0];
        const agents = result.agents ?? [];
        // A level set on the computer since the last reply is kept: an earlier selection would replace it.
        const dropped = !!selected && projectEffortUnknown(selected);
        this.update({ projects: result.projects, agents, projectId: this.state.projectId ?? selected?.id, selection: dropped ? undefined : this.state.selection ?? (selected ? projectSelection(selected, agents) : undefined), ...(dropped ? { selectionEffortPicked: false } : {}), notice: result.kind === "choicesChanged" ? "Choices changed on the computer. Review your selection before starting again." : result.projects.length ? undefined : "No saved projects. Add a project on this computer." });
        break;
      }
      case "branches": {
        if (kind !== "describeBranches" || this.state.projectId !== result.projectId) throw new Error("The computer replied for a different project.");
        const { projectId, revision, branches } = result;
        this.update({ branches: { projectId, revision, branches }, notice: undefined, error: undefined });
        break;
      }
      case "handoffChoices":
        if (kind !== "describeHandoff" || result.threadId !== this.options.threadId) throw new Error("The computer replied for a different session.");
        this.update({ handoff: result, error: undefined, notice: undefined });
        break;
      case "sessionSettings":
      case "sessionUpdated":
      case "sessionChanged": {
        this.needsDescription = false;
        if (result.session.threadId !== this.options.threadId) throw new Error("The computer replied for a different session.");
        const session = result.session;
        const accepted = result.kind === "sessionUpdated";
        if (session.pending && (accepted || !this.state.settings?.pending)) { this.ackUntil = Date.now() + 35_000; this.ackReads = 0; }
        if (!session.pending) this.ackUntil = 0;
        const replaced = accepted || !this.state.editDirty;
        this.update({ settings: session, edit: replaced ? requestedSettings(session) : this.state.edit ?? requestedSettings(session), editDirty: accepted ? false : this.state.editDirty ?? false, effortPicked: replaced ? false : this.state.effortPicked, notice: result.kind === "sessionChanged" ? "Settings changed on the computer. Your selection is kept; review it before applying." : session.pending ? "Saved on the computer. Waiting for the agent to apply the change…" : accepted ? "Settings applied." : undefined });
        break;
      }
      case "sessionChanges": {
        if (kind !== "readSessionChanges" || result.threadId !== this.options.threadId) throw new Error("The computer replied for a different session.");
        const { threadId, files, patch, truncated } = result;
        this.update({ changes: { threadId, files, patch, truncated }, notice: undefined, error: undefined });
        break;
      }
      case "compacted":
        if (kind !== "compactSession" || result.threadId !== this.options.threadId) throw new Error("The computer replied for a different session.");
        this.update({ error: undefined, notice: "The computer accepted compaction." });
        break;
      case "created": this.createdSince = Date.now(); this.update({ created: { threadId: result.threadId, origin: result.origin, ready: false }, notice: "Session started on the computer. Waiting for its encrypted history…" }); break;
      case "refused":
        this.needsDescription = false;
        this.update({
          error: result.message, notice: undefined,
          ...(result.code === "branch_changed" ? { branches: undefined } : {}),
        });
        break;
      case "uncertain":
        if (kind === "describeBranches" || kind === "describeHandoff") {
          const what = kind === "describeBranches" ? "branches" : "available agents";
          this.update({ notice: undefined, error: `Couldn’t read ${what}. Try again.` });
        } else {
          const notice = "The computer could not confirm this request. It may already have run. Refresh the session before trying again.";
          this.update({ notice });
        }
        break;
    }
    await this.persist();
  }
  opened() {
    if (!this.state.created?.ready) return;
    this.update({ created: undefined, draft: "" });
    void this.persist().catch((e) => this.update({ error: message(e) }));
  }
}
export function availableBranches(state: Pick<ComputerState, "branches">, project?: ComputerProjectChoice): string[] | undefined {
  const list = state.branches;
  return list && project && list.projectId === project.id && list.revision === project.revision ? list.branches : undefined;
}

// Gateway's words that send the person to pay become a fact (`shown-error.ts`); the app's own words stay.
function message(e: unknown) { if (e instanceof CoreError) return gatewayLacksRoute(e) ? GATEWAY_TOO_OLD : shownError(e); return e instanceof Error ? e.message : String(e); }

const owners = new WeakMap<CoreClient, Map<string, Promise<ComputerSession>>>();
/** A route releases only its foreground lease; the same account and phone reacquire the unresolved request. */
export function computerSession(options: ConstructorParameters<typeof ComputerSession>[0]): Promise<ComputerSession> {
  let sessions = owners.get(options.core);
  if (!sessions) { sessions = new Map(); owners.set(options.core, sessions); }
  const key = JSON.stringify([options.scope.gateway, options.scope.tenantId, options.scope.personId, options.computerId, options.threadId, options.sender.deviceId,
    Array.from(options.sender.holder.encryptionKey), Array.from(options.sender.holder.signingKey)]);
  let session = sessions.get(key);
  if (!session) {
    const made = new ComputerSession(options);
    session = made.restore().then(() => made);
    sessions.set(key, session);
  }
  return session;
}

export function projectRoutes(project: ComputerProjectChoice | undefined, agents: readonly ComputerAgentChoices[]) { return agents.find((a) => a.agent === project?.settings.agent)?.routes ?? []; }
export function projectSelection(project: ComputerProjectChoice, agents: readonly ComputerAgentChoices[]): ComputerSelection | undefined {
  // A selection replaces the project's level, so a level this phone does not know goes out as no selection, and the computer keeps it.
  if (projectEffortUnknown(project)) return;
  const route = projectRoutes(project, agents).find((r) => r.via === project.settings.via && r.payer === project.payer?.kind && r.state === "usable");
  if (!route) return;
  const model = project.settings.model ?? route.defaultModel;
  const effort = route.models.find((m) => m.id === model)?.efforts.find((e) => e === project.settings.effort) ?? null;
  return { via: route.via, payer: route.payer, model, effort };
}
export function validSettings(models: readonly { id: string; efforts: ComputerEffort[] }[], edit: { model: string | null; effort: ComputerEffort | null }) {
  if (edit.model === null) return edit.effort === null;
  const model = models.find((m) => m.id === edit.model);
  return !!model && (edit.effort === null || model.efforts.includes(edit.effort));
}
export function validSelection(project: ComputerProjectChoice, agents: readonly ComputerAgentChoices[], selection: ComputerSelection) {
  const route = projectRoutes(project, agents).find((r) => r.via === selection.via && r.payer === selection.payer);
  return route?.state === "usable" && validSettings(route.models, selection);
}

/** An update always carries a level, and the computer stores it. Without a level the person chose, it would replace one set on the computer. */
export function replacesComputerEffort(session: ComputerSessionSettings, edit: { effort: ComputerEffort | null }, picked?: boolean) {
  return !!session.effortUnknown && edit.effort === null && !picked;
}
export function projectEffortUnknown(project: ComputerProjectChoice) {
  return project.settings.effort !== null && !isComputerEffort(project.settings.effort);
}
/** A selection replaces the project's level as `replacesComputerEffort` describes for an update. */
export function replacesProjectEffort(project: ComputerProjectChoice, selection: ComputerSelection, picked?: boolean) {
  return projectEffortUnknown(project) && selection.effort === null && !picked;
}
/** A level the person picked stays picked until a model change drops it to none. */
function stillPicked(before: ComputerEffort | null | undefined, after: ComputerEffort | null, picked: boolean | undefined, pickedNow: boolean) {
  const dropped = after === null && before !== null && before !== undefined;
  return pickedNow || (!!picked && !dropped);
}

export function requestedSettings(session: ComputerSessionSettings) {
  return { model: session.pending?.model !== undefined ? session.pending.model : session.model, effort: session.pending?.effort !== undefined ? session.pending.effort : session.effort };
}
