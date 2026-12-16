/**
 * The drawer's sessions as the desktop's sidebar groups them (GPUI `sidebar_groups.rs`): Projects, then
 * Recent. A Code session whose title this phone opened sits under its project; a chat, and a Code session whose title
 * is locked or still opening, sit in Recent. Locked ones at rest share one row there. A session is in one place, never
 * two. No React Native, so vitest runs it.
 */
import { originLabel, type UnifiedSession } from "@nexus/kit/session-history";
import { cloudTrees, type CloudListRow } from "./cloud-sessions";
import { agentName, type TitleState } from "./code-sessions";

/**
 * A session's state as its mark shows it (GPUI `sidebar.rs` `status_mark`). `working`: the agent runs. `needsYou`: it
 * waits on an approval or a question. `failed`: it ended in an error. `idle`: anything else, a chat included.
 */
export type RowState = "working" | "needsYou" | "failed" | "idle";

export function rowState(session: UnifiedSession, titles: Record<string, TitleState>): RowState {
  if (session.source === "chat") return "idle";
  const status = session.thread.status;
  if (status === "error") return "failed";
  if (status !== "running") return "idle";
  const title = titles[session.id];
  return title?.state === "open" && title.waiting ? "needsYou" : "working";
}

const active = (state: RowState) => state === "working" || state === "needsYou";

/** A session that works or waits on you by its readable status alone: the drawer loads every one of them. */
export const activeSession = (session: UnifiedSession): boolean => active(rowState(session, {}));

/** A computer session this phone holds no key for, or whose key did not open. */
export function lockedSession(session: UnifiedSession, titles: Record<string, TitleState>): boolean {
  const state = session.source === "synced" ? titles[session.id]?.state : undefined;
  return state === "no-key" || state === "unreadable";
}

/** A locked session at rest: Recents counts it in one "N locked sessions" row instead of a row of its own. */
const foldsLocked = (session: UnifiedSession, titles: Record<string, TitleState>) =>
  lockedSession(session, titles) && !active(rowState(session, titles));
/** How often the list reads ahead for them past its first page, besides when the drawer opens. */
export const READ_AHEAD_MS = 60_000;
export const aheadDue = (last: number, now: number): boolean => now - last >= READ_AHEAD_MS;

/** The first `rows` sessions at rest or failed, and every one that works or needs you. */
function capIdle<T>(items: readonly T[], state: (item: T) => RowState, rows: number): { kept: T[]; more: boolean } {
  let idle = 0;
  const kept = items.filter((item) => active(state(item)) || idle++ < rows);
  return { kept, more: idle > rows };
}

/** What a row says in place of its age while its session works or waits on you. None at rest or failed. */
export function stateWord(state: RowState): "Working" | "Needs you" | null {
  return state === "working" ? "Working" : state === "needsYou" ? "Needs you" : null;
}

/** All Sessions puts pending decisions first, then sorts completed and other inactive work by day. */
export function sessionSections(sessions: UnifiedSession[], titles: Record<string, TitleState>, now = new Date()) {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime();
  const groups: Record<"Needs you" | "Running" | "Done today" | "Yesterday" | "Earlier", UnifiedSession[]> = {
    "Needs you": [], Running: [], "Done today": [], Yesterday: [], Earlier: [],
  };
  for (const session of sessions) {
    const state = rowState(session, titles);
    const at = Date.parse(session.updatedAt);
    const title = state === "needsYou" ? "Needs you" : state === "working" ? "Running"
      : at >= today ? "Done today" : at >= yesterday ? "Yesterday" : "Earlier";
    groups[title].push(session);
  }
  return Object.entries(groups).flatMap(([title, data]) => data.length ? [{ key: title, title, data }] : []);
}

/** The strongest state among sessions a folded project hides: Needs you outranks Working. None when neither shows. */
export function loudest(states: Iterable<RowState>): "working" | "needsYou" | null {
  let found: "working" | "needsYou" | null = null;
  for (const state of states) {
    if (state === "needsYou") return "needsYou";
    if (state === "working") found = "working";
  }
  return found;
}

export interface ProjectGroup {
  key?: string;
  /** The project's name, as the session's opened title carries it. */
  name: string;
  /** Newest first. */
  sessions: UnifiedSession[];
}

/** How many sessions at rest Recent shows before See all. Working and needs-you sessions always show. */
export const RECENT_ROWS = 8;

export interface DrawerGroups {
  projects: ProjectGroup[];
  recent: UnifiedSession[];
  more: boolean;
  /** Locked sessions at rest, left out of Recent: its last row counts them. */
  locked: number;
}

/**
 * `sessions` (newest first) as Projects and Recent. Projects are in the order of their newest session; Recent keeps
 * every working or needs-you session and the first `recentRows` of the rest, and `more` says whether it held more.
 */
export function drawerGroups(
  sessions: readonly UnifiedSession[],
  titles: Record<string, TitleState>,
  recentRows = RECENT_ROWS,
): DrawerGroups {
  const projects = new Map<string, ProjectGroup>();
  const recent: UnifiedSession[] = [];
  let locked = 0;
  for (const session of sessions) {
    if (foldsLocked(session, titles)) {
      locked += 1;
      continue;
    }
    const name = projectOf(session, titles);
    if (!name) {
      recent.push(session);
      continue;
    }
    const group = projects.get(name);
    if (group) group.sessions.push(session);
    else projects.set(name, { name, sessions: [session] });
  }
  const { kept, more } = capIdle(recent, (session) => rowState(session, titles), recentRows);
  return { projects: [...projects.values()], recent: kept, more, locked };
}

function projectOf(session: UnifiedSession, titles: Record<string, TitleState>): string | null {
  if (session.source !== "synced") return null;
  const title = titles[session.id];
  return title?.state === "open" ? title.title.projectName.trim() || null : null;
}

export function projectComputer(group: ProjectGroup, titles: Record<string, TitleState>): string | undefined {
  const origins = group.sessions.flatMap((session) => {
    const title = titles[session.id];
    return title?.state === "open" && title.title.origin ? [title.title.origin] : [];
  });
  const first = origins[0];
  if (first?.kind === "computer" && origins.every((origin) => origin.kind === "computer" && origin.computerId === first.computerId)) return first.computerId;
}

export const DRAWER_GROUPINGS = [
  { key: "folder", label: "Folder" },
  { key: "machine", label: "Machine" },
  { key: "status", label: "Status" },
  { key: "none", label: "None" },
] as const;
export type DrawerGrouping = (typeof DRAWER_GROUPINGS)[number]["key"];

export function groupDrawerSessions(
  sessions: readonly UnifiedSession[],
  titles: Record<string, TitleState>,
  grouping: DrawerGrouping,
): DrawerGroups {
  switch (grouping) {
    case "folder":
      return drawerGroups(sessions, titles);
    case "none":
      return { projects: [], recent: [...sessions], more: false, locked: 0 };
    case "status": {
      const sections = new Map<string, UnifiedSession[]>([["Waiting on you", []], ["Working", []], ["Idle and done", []]]);
      for (const session of sessions) {
        const state = rowState(session, titles);
        const name = state === "needsYou" ? "Waiting on you" : state === "working" ? "Working" : "Idle and done";
        sections.get(name)?.push(session);
      }
      return { projects: [...sections].flatMap(([name, rows]) => rows.length ? [{ name, sessions: rows }] : []), recent: [], more: false, locked: 0 };
    }
    case "machine": {
      const machines = new Map<string, ProjectGroup>();
      for (const session of sessions) {
        const decrypted = titles[session.id];
        const origin = session.source === "synced" && decrypted?.state === "open" ? decrypted.title.origin ?? session.origin : session.origin;
        const name = originLabel(origin);
        const key = origin.kind === "computer" ? `computer:${origin.computerId}`
          : origin.kind === "cloud" ? `cloud:${origin.machineId}` : origin.kind;
        const group = machines.get(key);
        if (group) group.sessions.push(session);
        else machines.set(key, { key, name, sessions: [session] });
      }
      return { projects: [...machines.values()], recent: [], more: false, locked: 0 };
    }
    default: {
      const exhaustive: never = grouping;
      return exhaustive;
    }
  }
}

/**
 * One row of the drawer and the full list: a Chat or computer session, or a cloud session (`cloud-sessions.ts`). Cloud
 * and computer sessions sit in one list, with the same marks.
 */
export type DrawerEntry =
  | { kind: "session"; key: string; updatedAt: string; state: RowState; session: UnifiedSession }
  | { kind: "cloud"; key: string; updatedAt: string; state: RowState; cloud: CloudListRow; children: CloudListRow[] };

export interface EntryGroup {
  key?: string;
  name: string;
  /** Needs you first, then newest first. */
  entries: DrawerEntry[];
}

const sessionEntry = (session: UnifiedSession, titles: Record<string, TitleState>): DrawerEntry =>
  ({ kind: "session", key: `${session.source}:${session.id}`, updatedAt: session.updatedAt, state: rowState(session, titles), session });
/** A root cloud session with its subsessions under it. It sorts as its loudest session, so a child that needs you shows. */
const cloudEntry = ({ row, children }: { row: CloudListRow; children: CloudListRow[] }): DrawerEntry => {
  const newest = [row, ...children].reduce((a, b) => Date.parse(b.updatedAt) > Date.parse(a.updatedAt) ? b : a).updatedAt;
  const state = children.some((child) => child.state === "needsYou") ? "needsYou" : row.state;
  return { kind: "cloud", key: row.key, updatedAt: newest, state, cloud: row, children };
};

/**
 * Sessions that need you come first, so a project's first rows always show them; the rest keep their
 * order, newest first.
 */
export function needsYouFirst(entries: readonly DrawerEntry[]): DrawerEntry[] {
  const newest = [...entries].sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
  return [...newest.filter((entry) => entry.state === "needsYou"), ...newest.filter((entry) => entry.state !== "needsYou")];
}

/**
 * The drawer's groups with the cloud sessions in them (`groupDrawerSessions` for the rest). By folder, a cloud session
 * joins its project's group by name, or starts one; one with no project sits in Recent. By machine, cloud sessions are
 * one group, Cloud. By status, each joins its state's group.
 */
export function drawerEntries(
  sessions: readonly UnifiedSession[],
  titles: Record<string, TitleState>,
  grouping: DrawerGrouping,
  cloud: readonly CloudListRow[] = [],
  recentRows = RECENT_ROWS,
): { projects: EntryGroup[]; recent: DrawerEntry[]; more: boolean; locked: number } {
  const base = grouping === "folder" ? drawerGroups(sessions, titles, Number.MAX_SAFE_INTEGER) : groupDrawerSessions(sessions, titles, grouping);
  const projects = base.projects.map((group): EntryGroup => ({ ...(group.key ? { key: group.key } : {}), name: group.name, entries: group.sessions.map((session) => sessionEntry(session, titles)) }));
  const recent = base.recent.map((session) => sessionEntry(session, titles));
  const groupNamed = (name: string, key?: string) => {
    const found = projects.find((group) => key ? group.key === key : !group.key && group.name.toLowerCase() === name.toLowerCase());
    if (found) return found;
    const made: EntryGroup = { ...(key ? { key } : {}), name, entries: [] };
    projects.push(made);
    return made;
  };
  for (const tree of cloudTrees(cloud)) {
    const row = tree.row;
    const entry = cloudEntry(tree);
    if (grouping === "folder" && row.project) groupNamed(row.project).entries.push(entry);
    else if (grouping === "machine") groupNamed("Cloud", "cloud").entries.push(entry);
    else if (grouping === "status") groupNamed(entry.state === "needsYou" ? "Waiting on you" : entry.state === "working" ? "Working" : "Idle and done").entries.push(entry);
    else recent.push(entry);
  }
  const ordered = needsYouFirst(recent);
  const { kept, more } = grouping === "folder" ? capIdle(ordered, (entry) => entry.state, recentRows) : { kept: ordered, more: false };
  return {
    projects: projects.map((group) => ({ ...group, entries: needsYouFirst(group.entries) })),
    recent: kept,
    more: base.more || more,
    locked: base.locked,
  };
}

/** The full Sessions list's sections, as `sessionSections` makes them, for computer, Chat and cloud sessions alike. */
export function entrySections(entries: readonly DrawerEntry[], now = new Date()) {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime();
  const groups: Record<"Needs you" | "Running" | "Done today" | "Yesterday" | "Earlier", DrawerEntry[]> = {
    "Needs you": [], Running: [], "Done today": [], Yesterday: [], Earlier: [],
  };
  for (const entry of [...entries].sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))) {
    const at = Date.parse(entry.updatedAt);
    const title = entry.state === "needsYou" ? "Needs you" : entry.state === "working" ? "Running"
      : at >= today ? "Done today" : at >= yesterday ? "Yesterday" : "Earlier";
    groups[title].push(entry);
  }
  return Object.entries(groups).flatMap(([title, data]) => data.length ? [{ key: title, title, data }] : []);
}

/** Every session as an entry: computer and Chat sessions, then cloud ones. */
export const allEntries = (sessions: readonly UnifiedSession[], titles: Record<string, TitleState>, cloud: readonly CloudListRow[] = []): DrawerEntry[] =>
  [...sessions.map((session) => sessionEntry(session, titles)), ...cloudTrees(cloud).map(cloudEntry)];

const filterName = (name: string) => name.trim().toLowerCase().replace(/[ -]+/g, "-");
const sessionAgent = (session: UnifiedSession) => session.source === "synced" ? (session.thread.agent ?? null) : "nexus";

export function drawerAgents(sessions: readonly UnifiedSession[], cloud: readonly CloudListRow[] = []): { id: string; label: string }[] {
  const names = new Map<string, string>();
  for (const id of [...sessions.map(sessionAgent), ...cloud.map((row) => row.agent)]) {
    if (id && !names.has(id)) names.set(id, agentName(id) ?? id);
  }
  return [...names].map(([id, label]) => ({ id, label })).sort((a, b) => a.label.localeCompare(b.label));
}

function agentFilter(query: string): ((id: string | null) => boolean) | undefined {
  const name = filterName(query.replace(/^agent:\s*/i, ""));
  if (!name) return;
  return (id) => id !== null && [id, agentName(id) ?? id].some((value) => filterName(value) === name);
}

export function filterDrawerSessions(sessions: readonly UnifiedSession[], query: string): readonly UnifiedSession[] {
  const matches = agentFilter(query);
  return matches ? sessions.filter((session) => matches(sessionAgent(session))) : sessions;
}

export function filterCloudSessions(rows: readonly CloudListRow[], query: string): readonly CloudListRow[] {
  const matches = agentFilter(query);
  return matches ? rows.filter((row) => matches(row.agent)) : rows;
}
