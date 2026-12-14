import { CoreError, type CloudHistoryEventPage, type CloudMachine, type CloudStopReason, type Session, type SessionLifecycle } from "@nexus/kit";
import type { RelayApproval } from "@nexus/kit/cloud-relay";
import { cloudSessionTitle, mergeCloudHistoryEvents } from "@nexus/kit/cloud-session-helpers";
import { CLOUD_OFF, cloudOff } from "./cloud-off";
import { LIMIT_REACHED, shownError } from "./shown-error";

export const NOT_IN_ORG = "This session isn't in this organization.";
/** What the lists say when a read of the cloud sessions failed: the rows shown are the last ones read. */
export const STALE = "Couldn’t refresh cloud sessions.";

/**
 * Gateway's message for a route it does not have: the router's fallback, and every sessions route while the sessions
 * API is off. A missing session says "no such session", and a missing machine "no such cloud machine".
 */
const NO_ROUTE = "no such endpoint";

/**
 * Whether Gateway returned a missing record on a Cloud route. A missing route has its own 404 message.
 */
export function sessionMissing(error: unknown): boolean {
  return error instanceof CoreError && error.status === 404 && error.message !== NO_ROUTE;
}

/**
 * An error of a cloud call in the person's words. `about` is what the call read: `list` (the sessions list, a new
 * session's choices), where a 404 means the routes are off; or `session` (one session, its machine or its history),
 * where a 404 means it is not in this organization, unless the route itself is missing. A project start names the
 * project in GitHub errors.
 */
export function cloudError(error: unknown, about: "list" | "session" | "project" = "list"): string {
  if (error instanceof CoreError) {
    const source = about === "project" ? "this project's repositories" : "this repository";
    if (error.code === "github_connection_required" || error.code === "credentials_required" || error.code === "connection_required") return `Connect your GitHub account to show you can read ${source}.`;
    if (error.code === "connection_expired") return "Reconnect your GitHub account, then try again.";
    if (error.code === "account_required") return `Choose the GitHub account that can read ${source}.`;
    if (error.code === "repo_setup_unavailable") return about === "project" ? "This project's setup is unavailable in Cloud." : "The Nexus GitHub App cannot access this repository.";
    if (error.code === "project_archived") return "This project is archived.";
    if (error.code === "project_has_no_repos") return "This project has no repositories.";
    if (error.code === "project_id_unsupported") return "Project starts are unavailable in Cloud.";
    if (error.code === "payer_unsupported") return "This payer is unavailable in Cloud.";
    if (error.code === "session_ended") return "This session ended. Start a new one to go on.";
    // Gateway's words for these name Billing as the way to run more, which the phone may not (App Review 3.1.1).
    if (error.code === "cloud_trial_limit") return "This organization ran all the cloud time it has for now.";
    if (error.code === "cloud_trial_busy") return "Another cloud machine is running. Put it to sleep or try again in a few minutes.";
    if (error.code === "budget_exceeded") return LIMIT_REACHED;
    if (sessionMissing(error)) {
      if (about === "session") return NOT_IN_ORG;
      if (about === "project") return "This project is unavailable.";
    }
    if (cloudOff(error)) return CLOUD_OFF;
  }
  // Any other words that send the person to pay become a fact (`shown-error.ts`).
  return error instanceof Error ? shownError(error, "Could not reach Cloud sessions.") : "Could not reach Cloud sessions.";
}

/**
 * A cloud session as the phone lists it, one row for each: a session Gateway started (`/v1/sessions`, `cs_…`), or a
 * desktop session's cloud machine (`/v1/cloud/machines`, one machine for each desktop session). Both are the
 * workbench thread `threadId` on the machine `machineId`, and that pair is what a push names.
 */
export interface CloudRow {
  /** `cloud:<machine>` (a machine has one session), or `cloud:<cs_…>` before its machine is known. */
  key: string;
  /** A session Gateway started: its `cs_…`. Null for a desktop session's machine. */
  sessionId: string | null;
  machineId: string | null;
  /** The machine's state, null with no machine. Missing on a row this device cached before it kept the state. */
  machineState?: CloudMachine["state"] | null;
  threadId: string | null;
  title: string;
  /** The project, as the desktop names it: the repository's name. Null when Gateway does not say. */
  project: string | null;
  /** The Gateway session's agent. Null for a desktop session's machine. */
  agent: string | null;
  updatedAt: string;
  /** Its agent may be working: the machine is up and the session can run. */
  live: boolean;
  starting: "queued" | "creating" | "starting" | null;
  queuedUntil: string | null;
  /** Gateway's lifecycle, when it says one. Null for a machine's row, and for an older Gateway. */
  lifecycle: SessionLifecycle | null;
  /** It ended in a failure: the session, or its machine. */
  failed: boolean;
  /** The machine sleeps, or is gone: no host answers until it wakes. */
  asleep: boolean;
  sleptBecause: CloudStopReason | null;
  /** A subsession: the first session of its tree. Null for a root. */
  rootId: string | null;
}

const MACHINE_DOWN: ReadonlySet<CloudMachine["state"]> = new Set(["sleeping", "stopping", "failed", "gone"]);

type SleepDetail = Readonly<{ text: string; blocksSend: boolean }>;
const SLEEP_DETAILS: Readonly<Record<CloudStopReason, SleepDetail | null>> = {
  idle: { text: "Asleep after a while with nothing to do. A message wakes it.", blocksSend: false },
  max_run: { text: "Asleep after its longest run. A message starts a new run.", blocksSend: false },
  budget: { text: LIMIT_REACHED, blocksSend: true },
  not_enabled: { text: CLOUD_OFF, blocksSend: true },
  resize: null,
};

export function cloudSleepDetail(reason: CloudStopReason | null): SleepDetail | null {
  return reason === null ? null : SLEEP_DETAILS[reason];
}

type MachineStatus = Pick<CloudMachine, "state" | "stopReason">;

function machineSleeping(state: CloudMachine["state"]): boolean {
  return state === "sleeping" || state === "stopping";
}

function machineResizing(machine: MachineStatus): boolean {
  return machineSleeping(machine.state) && machine.stopReason === "resize";
}

function machineStarting(machine: MachineStatus): CloudRow["starting"] {
  if (machineResizing(machine)) return "starting";
  const { state } = machine;
  return state === "queued" || state === "creating" || state === "starting" ? state : null;
}

function machineRowStatus(machine: MachineStatus | null | undefined): Pick<CloudRow, "asleep" | "starting" | "sleptBecause"> {
  if (!machine) return { asleep: false, starting: null, sleptBecause: null };
  const starting = machineStarting(machine);
  const asleep = !starting && MACHINE_DOWN.has(machine.state);
  const reason = machine.stopReason;
  const sleptBecause = asleep && machineSleeping(machine.state)
    && typeof reason === "string" && Object.prototype.hasOwnProperty.call(SLEEP_DETAILS, reason) ? reason : null;
  return { asleep, starting, sleptBecause };
}

/** `owner/name` (or a URL) as the desktop's project name: `name`. */
export function projectOfRepo(repo: string | null | undefined): string | null {
  const name = repo?.trim().replace(/\.git$/i, "").replace(/\/+$/, "").split(/[/:]/).pop()?.trim();
  return name || null;
}

/**
 * Gateway's sessions and machines as one list, newest first. A session's machine is listed once, as the session. A
 * machine made before sessions (no `sessionId`) holds no session, so it is left out.
 */
export function cloudRows(sessions: readonly Session[], machines: readonly CloudMachine[]): CloudRow[] {
  const rows: CloudRow[] = [];
  const held = new Set<string>();
  for (const session of sessions) {
    // A desktop session's machine lease: no repository and no thread of its own. Its machine's row stands for it.
    if (session.agent === "desktop") continue;
    const machine = session.machine;
    if (machine) held.add(machine.id);
    const status = machineRowStatus(machine);
    const starting = !machine && session.state === "starting" ? "creating" : status.starting;
    rows.push({
      key: `cloud:${machine?.id ?? session.id}`,
      sessionId: session.id,
      machineId: machine?.id ?? null,
      machineState: machine?.state ?? null,
      threadId: session.threadId,
      title: cloudSessionTitle(session),
      project: projectOfRepo(session.repo),
      agent: session.agent,
      updatedAt: session.updatedAt,
      ...status,
      live: (session.state === "running" || session.state === "starting") && !status.asleep && !starting,
      starting,
      queuedUntil: machine?.queuedUntil ?? null,
      lifecycle: session.lifecycle ?? null,
      failed: session.state === "failed" || machine?.state === "failed" || machine?.state === "gone",
      rootId: session.depth ? session.rootSessionId ?? session.parentSessionId ?? null : null,
    });
  }
  for (const machine of machines) {
    if (held.has(machine.id) || !machine.sessionId) continue;
    const status = machineRowStatus(machine);
    rows.push({
      key: `cloud:${machine.id}`,
      sessionId: null,
      machineId: machine.id,
      machineState: machine.state,
      threadId: machine.sessionId,
      title: machine.title?.trim() || machine.name || "Cloud session",
      project: null,
      agent: null,
      updatedAt: machine.sleepingSince ?? machine.createdAt,
      ...status,
      live: !status.asleep && !status.starting,
      queuedUntil: machine.queuedUntil ?? null,
      lifecycle: null,
      failed: machine.state === "failed",
      rootId: null,
    });
  }
  return rows.sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
}

/** A root cloud session and its subsessions, newest first. */
export type CloudTree<T extends Pick<CloudRow, "sessionId" | "rootId">> = { row: T; children: T[] };

/**
 * `rows` as trees: each subsession under its root, in the rows' order. A subsession whose root is not in `rows` (a
 * local agent session, or a root left out of the list) stays a tree of its own.
 */
export function cloudTrees<T extends Pick<CloudRow, "sessionId" | "rootId">>(rows: readonly T[]): CloudTree<T>[] {
  const trees = rows.map((row): CloudTree<T> => ({ row, children: [] }));
  const roots = new Map(trees.flatMap((tree) => !tree.row.rootId && tree.row.sessionId ? [[tree.row.sessionId, tree] as const] : []));
  return trees.filter((tree) => {
    const root = tree.row.rootId ? roots.get(tree.row.rootId) : undefined;
    root?.children.push(tree.row);
    return !root;
  });
}

/** The latest event of a session's history, as far as its row cares. */
export type LatestEvent = { kind: string; status?: string; at?: number };

/** The latest event's kind and status from a stored body; undefined when it does not read. */
export function latestOf(body: string | null | undefined, at?: number): LatestEvent | undefined {
  if (!body) return undefined;
  try {
    const value = JSON.parse(body) as { kind?: unknown; status?: unknown };
    if (typeof value?.kind !== "string") return undefined;
    return { kind: value.kind, ...(typeof value.status === "string" ? { status: value.status } : {}), ...(at !== undefined ? { at } : {}) };
  } catch {
    return undefined;
  }
}

/**
 * A cloud row's mark, as a computer session's (`drawer-groups.ts` `RowState`): its latest event asks you something
 * (an approval or a question), its agent works, it failed, or it rests. Gateway's lifecycle wins when it says one: the
 * row then reads only it. An older Gateway's row reads only that one event, as the computer sessions' list does.
 */
export function cloudRowState(
  row: Pick<CloudRow, "live" | "failed" | "starting" | "sleptBecause"> & { lifecycle?: SessionLifecycle | null },
  latest: LatestEvent | undefined,
): "working" | "needsYou" | "failed" | "idle" {
  if (row.starting) return "working";
  // A machine asleep on a spending limit or with cloud off does not wake on a message: it reads as failed, whatever the lifecycle.
  if (cloudSleepDetail(row.sleptBecause)?.blocksSend) return "failed";
  if (row.lifecycle) return LIFECYCLE_STATES[row.lifecycle];
  if (row.failed) return "failed";
  if (!row.live) return "idle";
  if (latest?.kind === "approval") return "needsYou";
  if (latest?.kind === "turnEnd") return latest.status === "error" ? "failed" : "idle";
  return "working";
}

/** The row mark of each lifecycle: a session that starts or runs works, and the rest rest. */
const LIFECYCLE_STATES: Record<SessionLifecycle, "working" | "needsYou" | "failed" | "idle"> = {
  starting: "working", running: "working", "needs-you": "needsYou", idle: "idle", asleep: "idle", failed: "failed", stopped: "idle",
};

/** The word of each lifecycle, for a session's header. */
const LIFECYCLE_WORDS: Record<SessionLifecycle, string> = {
  starting: "Starting", running: "Working", "needs-you": "Needs you", idle: "Idle", asleep: "Asleep", failed: "Failed", stopped: "Stopped",
};

/** Whether the agent is in a turn: its last `turnStart` has no `turnEnd` after it. */
export function turnOpen(events: readonly { kind: string }[]): boolean {
  for (let i = events.length - 1; i >= 0; i--) {
    const kind = events[i]!.kind;
    if (kind === "turnEnd") return false;
    if (kind === "turnStart") return true;
  }
  return false;
}

type SteerRow = Pick<CloudRow, "sessionId">;
type SteerAction =
  | ["send", SteerRow, hasFiles?: boolean]
  | ["approve", SteerRow, approval?: Pick<RelayApproval, "decision" | "answers">]
  | ["stop", SteerRow];

/** Gateway takes text-only messages and plain approvals for sessions it started. The host takes the other calls. */
export function steerRoute(...[action, row, input]: SteerAction): "gateway" | "host" {
  if (!row.sessionId || action === "stop") return "host";
  if (action === "approve") return input && input.decision !== "allowSession" && !input.answers ? "gateway" : "host";
  return input ? "host" : "gateway";
}

/** What the screen says after a message or an answer reached a sleeping session, until its host is online (P-153). */
export const WAKING = "Waking. Your message waits.";

/** Whether a session that was sent something while asleep still wakes: its host is not online, and its machine is not lost. */
export function stillWaking(machine: Pick<CloudMachine, "state" | "hostOnline"> | null | undefined): boolean {
  return !machine?.hostOnline && machine?.state !== "failed" && machine?.state !== "gone";
}

type RetryClock = { locale?: string; timeZone?: string };

export function formatCloudRetryTime(queuedUntil: string | null, { locale, timeZone }: RetryClock = {}): string | null {
  const at = new Date(queuedUntil ?? "");
  if (Number.isNaN(at.getTime())) return null;
  return at.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit", timeZone });
}

/**
 * The status word of a session's header. A machine that waits or boots says so first. Then Gateway's lifecycle gives
 * it when Gateway says one; otherwise it reads the session's state, the machine's and the transcript's. A message that
 * waits for a sleeping machine's host says "Waking" either way.
 */
export function cloudStatusWord(
  row: Pick<CloudRow, "failed" | "asleep"> & Partial<Pick<CloudRow, "starting" | "queuedUntil">> & { lifecycle?: SessionLifecycle | null },
  at: { asks: number; working: boolean; waking: boolean; stopped: boolean },
  clock?: RetryClock,
): string {
  if (row.starting === "queued") {
    const retry = formatCloudRetryTime(row.queuedUntil ?? null, clock);
    return retry ? `Waiting for a machine · tries again at ${retry}` : "Waiting for a machine";
  }
  if (row.starting) return "Starting machine";
  if (row.lifecycle === "failed" || row.lifecycle === "stopped") return LIFECYCLE_WORDS[row.lifecycle];
  if (at.asks || row.lifecycle === "needs-you") return "Needs you";
  if (row.lifecycle) return at.waking ? "Waking" : LIFECYCLE_WORDS[row.lifecycle];
  if (row.failed) return "Failed";
  if (at.working) return "Working";
  if (at.waking) return "Waking";
  if (row.asleep) return "Asleep";
  return at.stopped ? "Stopped" : "Idle";
}

/**
 * Whether a cloud session rests: stopped or failed, or its machine asleep or gone. Nothing new comes until a message
 * wakes it, so its screen reads it less often.
 */
export function cloudResting(session: Pick<Session, "state" | "lifecycle"> | undefined, machine: MachineStatus | null | undefined): boolean {
  if (machine && machineResizing(machine)) return false;
  if (machine && MACHINE_DOWN.has(machine.state)) return true;
  if (!session) return false;
  if (session.lifecycle) return session.lifecycle === "asleep" || session.lifecycle === "failed" || session.lifecycle === "stopped";
  return session.state !== "running" && session.state !== "starting";
}

/**
 * Where the next read of a thread's history starts: after the last event held, when the held page is that thread's.
 * Undefined: read its latest page.
 */
export function historyAfter(held: CloudHistoryEventPage | undefined, machineId: string, threadId: string): number | undefined {
  if (!held?.enabled || held.machineId !== machineId || held.threadId !== threadId) return undefined;
  return held.events.at(-1)?.seq;
}

/**
 * The history a session's screen shows once `next` came: the held events and the new ones, one of each `seq`.
 * `earlier` is a page before the held events ("Show earlier events"). A page of another thread, or one that leaves a
 * gap after the held events, takes their place. A page with nothing new keeps the held one, so nothing renders again.
 */
export function nextHistory(held: CloudHistoryEventPage | undefined, next: CloudHistoryEventPage, earlier = false): CloudHistoryEventPage | undefined {
  const sameThread = held?.machineId === next.machineId && held.threadId === next.threadId;
  if (earlier && (!sameThread || !held.enabled)) return held;
  if (!next.enabled || !sameThread || !held.events.length) return next;
  if (next.firstSeq === null && !earlier) return next;
  if (!next.events.length && next.firstSeq === held.firstSeq && next.lastSeq === held.lastSeq) return held;
  const first = next.events[0]?.seq;
  const last = held.events.at(-1)?.seq;
  if (!earlier && first !== undefined && last !== undefined && first > last + 1) return next;
  return {
    ...(earlier ? held : next),
    events: mergeCloudHistoryEvents(held.events, next.events).filter((event) => next.firstSeq === null || event.seq >= next.firstSeq),
  };
}

/** A cloud row with its mark, read from its latest event. */
export type CloudListRow = CloudRow & { state: ReturnType<typeof cloudRowState> };

/** The route of a cloud session's screen: by its `cs_…`, or by its machine and thread. */
export function cloudHref(row: Pick<CloudRow, "sessionId" | "machineId" | "threadId">, ask = false) {
  const params: Record<string, string> = row.sessionId
    ? { id: row.sessionId }
    : { id: row.machineId ?? "", ...(row.threadId ? { thread: row.threadId } : {}) };
  if (ask) params.ask = "1";
  return { pathname: "/cloud-sessions/[id]" as const, params };
}
