import { CoreError, type CloudHistoryEventPage, type CloudMachine, type CloudStopReason, type ChatSessionSummary, type Session, type SessionLifecycle, type SyncedThread } from "@nexus/kit";
import type { UnifiedSession } from "@nexus/kit/session-history";
import { describe, expect, it } from "vitest";
import { cloudError, cloudHref, cloudTrees, cloudResting, cloudRows, cloudRowState, cloudSleepDetail, cloudStatusWord, formatCloudRetryTime, historyAfter, latestOf, nextHistory, projectOfRepo, sessionMissing, steerRoute, type CloudListRow } from "./cloud-sessions";
import { CLOUD_OFF } from "./cloud-off";
import type { TitleState } from "./code-sessions";
import { allEntries, drawerAgents, drawerEntries, entrySections, filterCloudSessions, needsYouFirst, stateWord } from "./drawer-groups";
import { LIMIT_REACHED } from "./shown-error";

const at = (minutesAgo: number) => new Date(Date.UTC(2026, 10, 30, 12, 0) - minutesAgo * 60_000).toISOString();

const machine = (id: string, fields: Partial<CloudMachine> = {}): CloudMachine => ({
  id, sessionId: `t_${id}`, title: `Machine ${id}`, name: `Machine ${id}`, provider: "boat", size: "default", state: "ready", error: null,
  createdAt: at(30), sleepingSince: null, stopReason: null, queuedUntil: null, hostOnline: true, ...fields,
});

const session = (id: string, fields: Partial<Session> = {}): Session => ({
  id, repo: "acme/landing-page", agent: "claude", model: null, title: `Session ${id}`, state: "running", threadId: `t_${id}`, error: null,
  startedBy: { kind: "person", id: "usr_1" }, createdAt: at(60), updatedAt: at(10), stoppedAt: null, machine: machine(`cm_${id}`, { sessionId: null }),
  fencingToken: 1, runner: null, ...fields,
});

it("routes a message with files to the host even when Gateway started the session", () => {
  expect(steerRoute("send", { sessionId: "cs_1" }, true)).toBe("host");
  expect(steerRoute("send", { sessionId: "cs_1" }, false)).toBe("gateway");
});

describe("a cloud session's history on its screen", () => {
  const events = (...seqs: number[]) => seqs.map((seq) => ({ seq, at: seq, body: `{"kind":"text","seq":${seq}}` }));
  const page = (seqs: number[], fields: Partial<CloudHistoryEventPage> = {}): CloudHistoryEventPage => ({
    machineId: "cm_1", threadId: "t_1", enabled: true, firstSeq: 1, lastSeq: seqs.at(-1) ?? 0, events: events(...seqs), ...fields,
  });
  const seqs = (shown: CloudHistoryEventPage | undefined) => shown?.events.map((event) => event.seq);

  it("reads after the last event held, and the latest page for another thread or none held", () => {
    expect(historyAfter(page([4, 5, 6]), "cm_1", "t_1")).toBe(6);
    expect(historyAfter(page([4, 5, 6]), "cm_1", "t_2")).toBeUndefined();
    expect(historyAfter(page([]), "cm_1", "t_1")).toBeUndefined();
    expect(historyAfter(page([4], { enabled: false }), "cm_1", "t_1")).toBeUndefined();
    expect(historyAfter(undefined, "cm_1", "t_1")).toBeUndefined();
  });

  it("appends new events once each, and keeps the held page when nothing came", () => {
    const held = page([4, 5, 6]);
    expect(seqs(nextHistory(held, page([6, 7, 8])))).toEqual([4, 5, 6, 7, 8]);
    expect(nextHistory(held, page([], { lastSeq: 6 }))).toBe(held);
    // Earlier events go before the held ones, and the page keeps its place.
    expect(seqs(nextHistory(held, page([1, 2, 3], { lastSeq: 9 }), true))).toEqual([1, 2, 3, 4, 5, 6]);
    // A gap, or another thread, takes the held events' place.
    expect(seqs(nextHistory(held, page([200, 201])))).toEqual([200, 201]);
    expect(seqs(nextHistory(held, page([1], { threadId: "t_2" })))).toEqual([1]);
    // Events Gateway no longer keeps go.
    expect(seqs(nextHistory(held, page([7], { firstSeq: 5 })))).toEqual([5, 6, 7]);
  });

  it("rests when stopped, failed or asleep", () => {
    expect(cloudResting(session("a"), machine("cm_a"))).toBe(false);
    expect(cloudResting(session("a", { state: "starting", machine: null }), null)).toBe(false);
    expect(cloudResting(session("a", { state: "stopped" }), machine("cm_a"))).toBe(true);
    expect(cloudResting(session("a", { state: "failed" }), machine("cm_a"))).toBe(true);
    expect(cloudResting(session("a"), machine("cm_a", { state: "sleeping" }))).toBe(true);
    expect(cloudResting(undefined, machine("cm_a"))).toBe(false);
    expect(cloudResting(undefined, machine("cm_a", { state: "gone" }))).toBe(true);
  });
});

describe("cloudError", () => {
  it("says the cloud trial's limits in its own words, never Gateway's pointer to Billing (App Review 3.1.1)", () => {
    const limit = new CoreError(429, "the cloud trial ran all its time: add credits or a card in Billing to run more", "cloud_trial_limit");
    const busy = new CoreError(429, "a trial machine is already running: pick a plan in Billing to run more", "cloud_trial_busy");
    expect(cloudError(limit)).toBe("This organization ran all the cloud time it has for now.");
    expect(cloudError(busy)).toBe("Another cloud machine is running. Put it to sleep or try again in a few minutes.");
    for (const error of [limit, busy]) expect(cloudError(error)).not.toMatch(/billing|credits|card|plan|buy|pay/i);
  });

  it("tells a session missing from this organization from cloud sessions that are off", () => {
    const session = new CoreError(404, "no such session", "not_found");
    const machine = new CoreError(404, "no such cloud machine", "not_found");
    const route = new CoreError(404, "no such endpoint", "not_found");
    expect(cloudError(session, "session")).toBe("This session isn't in this organization.");
    expect(cloudError(machine, "session")).toBe("This session isn't in this organization.");
    // Every sessions route answers the missing route while the sessions API is off.
    expect(cloudError(route, "session")).toBe(CLOUD_OFF);
    // The list's 404 is the feature check, and a role that may not use them says the same.
    expect(cloudError(session)).toBe(CLOUD_OFF);
    expect(cloudError(new CoreError(403, "role required", "role_required"))).toBe(CLOUD_OFF);
    expect([session, machine, route].map(sessionMissing)).toEqual([true, true, false]);
    expect(sessionMissing(new CoreError(403, "no", "cloud_not_enabled"))).toBe(false);
  });

  it("falls back to Gateway's message for a code it does not know", () => {
    expect(cloudError(new CoreError(500, "the provider is down", "provider_down"))).toBe("the provider is down");
    expect(cloudError("nope")).toBe("Could not reach Cloud sessions.");
  });

  it("reports a missing project and an unsupported payer in the start form", () => {
    expect(cloudError(new CoreError(404, "no such project", "not_found"), "project")).toBe("This project is unavailable.");
    expect(cloudError(new CoreError(400, "This Gateway runs Cloud sessions on Nexus credits only.", "payer_unsupported"), "project"))
      .toBe("This payer is unavailable in Cloud.");
  });

  it("says a spent budget as a fact, and never passes on other words that send the person to pay (App Review 5.6)", () => {
    expect(cloudError(new CoreError(402, "This team's budget is spent. An owner can raise it in Billing.", "budget_exceeded"))).toBe("This organization has reached its usage limit.");
    const other = cloudError(new CoreError(402, "an owner can add credit in billing", "something_new"));
    expect(other).not.toMatch(/billing|credit/i);
  });
});

describe("the phone's cloud sessions, as one list", () => {
  it("lists a Gateway session once with its machine, then each desktop session's machine, newest first", () => {
    const rows = cloudRows(
      [session("cs_1")],
      [machine("cm_cs_1"), machine("cm_desk", { createdAt: at(5) }), machine("cm_old", { sessionId: null })],
    );
    expect(rows.map(({ key, sessionId, machineId, threadId, project, agent }) => ({ key, sessionId, machineId, threadId, project, agent }))).toEqual([
      { key: "cloud:cm_desk", sessionId: null, machineId: "cm_desk", threadId: "t_cm_desk", project: null, agent: null },
      { key: "cloud:cm_cs_1", sessionId: "cs_1", machineId: "cm_cs_1", threadId: "t_cs_1", project: "landing-page", agent: "claude" },
    ]);
  });

  it("lists a desktop session's machine lease as its machine, not as a Gateway session", () => {
    const lease = session("cs_desk", { agent: "desktop", repo: "", threadId: null, machine: machine("cm_desk", { sessionId: null }) });
    const rows = cloudRows([lease], [machine("cm_desk", { sessionId: "t_desk" })]);
    expect(rows.map(({ key, sessionId, threadId }) => [key, sessionId, threadId])).toEqual([["cloud:cm_desk", null, "t_desk"]]);
  });

  it("reads a sleeping machine as asleep and not live, and a failed one as failed", () => {
    const [asleep] = cloudRows([], [machine("cm_1", { state: "sleeping", sleepingSince: at(1) })]);
    expect(asleep).toMatchObject({ live: false, asleep: true, failed: false, updatedAt: at(1), machineState: "sleeping" });
    const [failed] = cloudRows([session("cs_1", { state: "failed" })], []);
    expect(failed).toMatchObject({ live: false, failed: true, machineState: "ready" });
    const [starting] = cloudRows([session("cs_2", { state: "starting", machine: null })], []);
    expect(starting?.machineState).toBeNull();
  });

  const status = { asks: 0, working: false, waking: false, stopped: false };
  it.each([
    ["budget", LIMIT_REACHED, true, "failed"],
    ["not_enabled", CLOUD_OFF, true, "failed"],
    ["idle", "Asleep after a while with nothing to do. A message wakes it.", false, "idle"],
    ["max_run", "Asleep after its longest run. A message starts a new run.", false, "idle"],
    ["resize", null, false, "working"],
    [null, null, false, "idle"],
  ] satisfies [CloudStopReason | null, string | null, boolean, CloudListRow["state"]][])(
    "maps a %s stop reason to the sleep line, Send restriction and list mark",
    (stopReason, line, blocksSend, mark) => {
      const detail = cloudSleepDetail(stopReason);
      expect(detail).toEqual(line === null ? null : { text: line, blocksSend });

      const sleeping = machine("cm_1", { state: "sleeping", stopReason });
      const rows = cloudRows([session("cs_1", { machine: sleeping })], [machine("cm_desk", { state: "sleeping", stopReason })]);
      expect(rows).toHaveLength(2);
      for (const row of rows) {
        expect(row.sleptBecause).toBe(stopReason === "resize" ? null : stopReason);
        expect(cloudRowState(row, { kind: "approval" })).toBe(mark);
      }
    },
  );

  it("marks a session asleep on a spending limit as failed, even when Gateway's lifecycle says asleep", () => {
    const [row] = cloudRows([session("cs_1", { lifecycle: "asleep", machine: machine("cm_1", { state: "sleeping", stopReason: "budget" }) })], []);
    expect(row).toMatchObject({ lifecycle: "asleep", sleptBecause: "budget" });
    expect(cloudRowState(row!, undefined)).toBe("failed");
  });

  it.each(["sleeping", "stopping"] as const)("treats a %s machine resizing as starting", (state) => {
    const resizing = machine("cm_1", { state, stopReason: "resize" });
    const [row] = cloudRows([], [resizing]);
    expect(row).toMatchObject({ starting: "starting", asleep: false, live: false });
    expect(cloudStatusWord(row!, status)).toBe("Starting machine");
    expect(cloudResting(undefined, resizing)).toBe(false);
  });

  it("drops an unknown stop reason and a stop reason left on a ready machine", () => {
    // A newer Gateway can return a reason this app does not know yet.
    const unknownReason = { ...machine("cm_unknown", { state: "sleeping" }), stopReason: "future_reason" } as unknown as CloudMachine;
    const rows = cloudRows([], [unknownReason, machine("cm_ready", { stopReason: "budget" })]);
    expect(rows.map((row) => row.sleptBecause)).toEqual([null, null]);
  });

  it.each([
    ["queued", "queued", false, false, "Waiting for a machine · tries again at 12:05"],
    ["creating", "creating", false, false, "Starting machine"],
    ["starting", "starting", false, false, "Starting machine"],
    ["ready", null, true, false, "Working"],
    ["sleeping", null, false, true, "Asleep"],
    ["stopping", null, false, true, "Asleep"],
    ["failed", null, false, true, "Failed"],
    ["gone", null, false, true, "Failed"],
  ] satisfies [CloudMachine["state"], CloudListRow["starting"], boolean, boolean, string][])(
    "lists a %s machine and gives its session the matching status",
    (state, starting, live, asleep, word) => {
      const retryAt = state === "queued" ? "2026-11-30T17:05:00Z" : null;
      const [gateway, desktop] = cloudRows(
        [session("cs_1", { state: "starting", machine: machine("cm_cs_1", { state, queuedUntil: retryAt }) })],
        [machine("cm_desk", { state, queuedUntil: retryAt })],
      );
      expect(gateway).toMatchObject({ starting, live, asleep, queuedUntil: retryAt, failed: state === "failed" || state === "gone" });
      expect(desktop).toMatchObject({ starting, live, asleep, queuedUntil: retryAt, failed: state === "failed" });
      const display = { ...status, working: live || !!starting };
      const clock = { locale: "en-GB", timeZone: "America/New_York" };
      expect(cloudStatusWord(gateway!, display, clock)).toBe(word);
      expect(cloudStatusWord(desktop!, display, clock)).toBe(state === "gone" ? "Asleep" : word);
    },
  );

  it("shows a starting Gateway session as creating before its machine exists", () => {
    const [row] = cloudRows([session("cs_1", { state: "starting", machine: null })], []);
    expect(row).toMatchObject({ starting: "creating", live: false, asleep: false, queuedUntil: null });
    expect(cloudStatusWord(row!, status)).toBe("Starting machine");
  });

  it("shows a queued machine without a retry time", () => {
    const [row] = cloudRows([], [machine("cm_1", { state: "queued" })]);
    expect(cloudStatusWord(row!, { ...status, working: true })).toBe("Waiting for a machine");
  });

  it("names the project as the desktop does: the repository's name", () => {
    expect(projectOfRepo("acme/landing-page")).toBe("landing-page");
    expect(projectOfRepo("https://github.com/acme/api.git")).toBe("api");
    expect(projectOfRepo("git@github.com:acme/api.git")).toBe("api");
    expect(projectOfRepo("")).toBeNull();
    expect(projectOfRepo(null)).toBeNull();
  });
});

describe("a cloud session's mark, from its latest event", () => {
  const live = { live: true, failed: false, starting: null, sleptBecause: null };
  it("needs you while its latest event asks, works otherwise, and rests after its turn", () => {
    expect(cloudRowState(live, { kind: "approval" })).toBe("needsYou");
    expect(cloudRowState(live, { kind: "text" })).toBe("working");
    expect(cloudRowState(live, undefined)).toBe("working");
    expect(cloudRowState(live, { kind: "turnEnd", status: "completed" })).toBe("idle");
    expect(cloudRowState(live, { kind: "turnEnd", status: "error" })).toBe("failed");
    expect(cloudRowState({ ...live, live: false }, { kind: "approval" })).toBe("idle");
    expect(cloudRowState({ ...live, failed: true }, { kind: "approval" })).toBe("failed");
  });

  it("keeps the working mark while a machine starts, even with old approval or failure events", () => {
    const [row] = cloudRows([], [machine("cm_1", { state: "starting" })]);
    expect(cloudRowState(row!, { kind: "approval" })).toBe("working");
    expect(cloudRowState(row!, { kind: "turnEnd", status: "error" })).toBe("working");
  });

  it("reads Gateway's lifecycle when it says one: a needs-you session shows Needs you in its row", () => {
    const [row] = cloudRows([session("cs_1", { state: "running", lifecycle: "needs-you" })], []);
    expect(row?.lifecycle).toBe("needs-you");
    expect(cloudRowState(row!, { kind: "text" })).toBe("needsYou");
    expect(stateWord(cloudRowState(row!, undefined))).toBe("Needs you");
    // An older Gateway omits it: the row reads its latest event, as it did.
    const [older] = cloudRows([session("cs_2")], []);
    expect(older?.lifecycle).toBeNull();
    expect(cloudRowState(older!, { kind: "text" })).toBe("working");
    expect(cloudRowState(older!, { kind: "approval" })).toBe("needsYou");
  });

  it("says each lifecycle in the header's words, as a row and the web do", () => {
    const words = (lifecycle: SessionLifecycle) => cloudStatusWord({ failed: false, asleep: false, lifecycle }, { asks: 0, working: true, waking: false, stopped: false });
    expect((["starting", "running", "needs-you", "idle", "asleep", "failed", "stopped"] as SessionLifecycle[]).map(words))
      .toEqual(["Starting", "Working", "Needs you", "Idle", "Asleep", "Failed", "Stopped"]);
    // A message that waits for a sleeping machine's host says Waking, and an open approval says Needs you.
    expect(cloudStatusWord({ failed: false, asleep: true, lifecycle: "asleep" }, { asks: 0, working: false, waking: true, stopped: false })).toBe("Waking");
    expect(cloudStatusWord({ failed: false, asleep: false, lifecycle: "running" }, { asks: 1, working: true, waking: false, stopped: false })).toBe("Needs you");
    // An older Gateway's words come from its state, its machine and the transcript, as before.
    expect(cloudStatusWord({ failed: false, asleep: false }, { asks: 0, working: true, waking: false, stopped: false })).toBe("Working");
    expect(cloudStatusWord({ failed: true, asleep: false }, { asks: 0, working: false, waking: false, stopped: false })).toBe("Failed");
  });

  it("reads the latest event's kind and status, and nothing from a body that does not read", () => {
    expect(latestOf(JSON.stringify({ kind: "turnEnd", status: "completed", text: "ignored" }), 5)).toEqual({ kind: "turnEnd", status: "completed", at: 5 });
    expect(latestOf("{not json")).toBeUndefined();
    expect(latestOf(null)).toBeUndefined();
    expect(latestOf(JSON.stringify({ status: "x" }))).toBeUndefined();
  });

  it("opens by its session id, or by its machine and thread, and asks for the approval from a push", () => {
    expect(cloudHref({ sessionId: "cs_1", machineId: "cm_1", threadId: "t_1" })).toEqual({ pathname: "/cloud-sessions/[id]", params: { id: "cs_1" } });
    expect(cloudHref({ sessionId: null, machineId: "cm_1", threadId: "t_1" }, true)).toEqual({ pathname: "/cloud-sessions/[id]", params: { id: "cm_1", thread: "t_1", ask: "1" } });
  });
});

describe("the machine's retry time", () => {
  it("formats the same instant in the person's time zone and locale", () => {
    const retryAt = "2026-11-30T17:05:00Z";
    expect(formatCloudRetryTime(retryAt, { locale: "en-GB", timeZone: "UTC" })).toBe("17:05");
    expect(formatCloudRetryTime(retryAt, { locale: "en-US", timeZone: "America/New_York" })).toBe("12:05 PM");
  });

  it("omits a missing or invalid timestamp", () => {
    expect(formatCloudRetryTime(null)).toBeNull();
    expect(formatCloudRetryTime("invalid")).toBeNull();
  });
});

const cloud = (key: string, state: CloudListRow["state"], project: string | null, minutesAgo: number): CloudListRow => ({
  key, sessionId: null, machineId: key, threadId: `t_${key}`, title: key, project, agent: null, updatedAt: at(minutesAgo),
  live: true, starting: null, queuedUntil: null, lifecycle: null, failed: false, asleep: false, sleptBecause: null, rootId: null, state,
});
const code = (id: string, minutesAgo: number, status: SyncedThread["status"] = "completed"): UnifiedSession => ({
  source: "synced", id, updatedAt: at(minutesAgo), thread: { threadId: id, status, lastSeq: 3, keyVersion: 1 } as SyncedThread, origin: { kind: "unknown" },
});
const chat = (id: string, minutesAgo: number): UnifiedSession => ({
  source: "chat", id, updatedAt: at(minutesAgo), chat: { id, title: id, updatedAt: at(minutesAgo) } as ChatSessionSummary, origin: { kind: "chat" },
});
const open = (projectName: string, waiting = false): TitleState => ({ state: "open", title: { title: "t", projectName }, ...(waiting ? { waiting } : {}) });
const keys = (entries: { key: string }[]) => entries.map(({ key }) => key);

describe("the drawer with cloud sessions in it", () => {
  it("lists cloud agents and keeps matching cloud rows when a filter is active", () => {
    const rows = cloudRows(
      [session("cs_claude"), session("cs_codex", { agent: "codex" })],
      [machine("cm_desk")],
    ).map((row): CloudListRow => ({ ...row, state: "idle" }));
    expect(drawerAgents([chat("one", 1)], rows)).toEqual([
      { id: "claude", label: "Claude Code" }, { id: "codex", label: "Codex" }, { id: "nexus", label: "Nexus" },
    ]);
    expect(keys(filterCloudSessions(rows, "agent: CLAUDE CODE"))).toEqual(["cloud:cm_cs_claude"]);
    expect(keys(filterCloudSessions(rows, "agent: codex"))).toEqual(["cloud:cm_cs_codex"]);
    expect(filterCloudSessions(rows, "")).toEqual(rows);
  });

  it("puts a cloud session under its project by name, and the sessions that need you first", () => {
    const sessions = [code("a", 1), code("b", 2), code("c", 3, "running"), chat("chat", 4)];
    const titles = { a: open("landing-page"), b: open("landing-page"), c: open("landing-page", true) };
    const groups = drawerEntries(sessions, titles, "folder", [cloud("cm_wait", "needsYou", "Landing-Page", 9), cloud("cm_api", "working", "api", 0), cloud("cm_none", "idle", null, 0)]);
    expect(groups.projects.map(({ name, entries }) => [name, keys(entries)])).toEqual([
      ["landing-page", ["synced:c", "cm_wait", "synced:a", "synced:b"]],
      ["api", ["cm_api"]],
    ]);
    expect(keys(groups.recent)).toEqual(["cm_none", "chat:chat"]);
  });

  it("keeps Recent's sessions at rest to its rows after the cloud sessions join it, and says it holds more", () => {
    const groups = drawerEntries([chat("one", 1), chat("two", 2)], {}, "folder", [cloud("cm_1", "needsYou", null, 50), cloud("cm_2", "idle", null, 0)], 2);
    expect(keys(groups.recent)).toEqual(["cm_1", "cm_2", "chat:one"]);
    expect(groups.more).toBe(true);
  });

  it("groups cloud sessions as Cloud by machine, and by their state by status", () => {
    const row = cloud("cm_1", "needsYou", "api", 0);
    expect(drawerEntries([], {}, "machine", [row]).projects.map(({ key, name }) => [key, name])).toEqual([["cloud", "Cloud"]]);
    expect(drawerEntries([], {}, "status", [row]).projects.map(({ name }) => name)).toEqual(["Waiting on you"]);
    expect(keys(drawerEntries([], {}, "none", [row]).recent)).toEqual(["cm_1"]);
  });

  it("orders needs you first, then newest first", () => {
    const entries = allEntries([chat("new", 0)], {}, [cloud("cm_old", "needsYou", null, 90), cloud("cm_mid", "working", null, 30)]);
    expect(keys(needsYouFirst(entries))).toEqual(["cm_old", "chat:new", "cm_mid"]);
  });

  it("puts a cloud session that needs you in the full list's first section", () => {
    const now = new Date(Date.UTC(2026, 10, 30, 12, 0));
    const sections = entrySections(allEntries([code("done", 5)], {}, [cloud("cm_wait", "needsYou", null, 600), cloud("cm_run", "working", null, 1)]), now);
    expect(sections.map(({ title, data }) => [title, keys(data)])).toEqual([["Needs you", ["cm_wait"]], ["Running", ["cm_run"]], ["Done today", ["synced:done"]]]);
  });
});

describe("cloud sessions as a tree", () => {
  const sub = (id: string, root: string, minutesAgo: number, state: CloudListRow["state"] = "idle"): CloudListRow =>
    ({ ...cloud(`cloud:${id}`, state, "api", minutesAgo), sessionId: id, rootId: root });
  const root = (id: string, minutesAgo: number, state: CloudListRow["state"] = "idle"): CloudListRow =>
    ({ ...cloud(`cloud:${id}`, state, "api", minutesAgo), sessionId: id });

  it("reads a session's root from Gateway's tree fields, and a root as none", () => {
    const [child, top] = cloudRows([
      session("cs_child", { parentSessionId: "cs_mid", rootSessionId: "cs_top", depth: 2, updatedAt: at(1) }),
      session("cs_top", { depth: 0, rootSessionId: null }),
    ], []);
    expect([child?.rootId, top?.rootId]).toEqual(["cs_top", null]);
    // A Gateway before the tree fields: every row is a root.
    expect(cloudRows([session("cs_old")], [])[0]?.rootId).toBeNull();
  });

  it("puts each subsession under its root, and keeps one whose root is not listed as its own", () => {
    const trees = cloudTrees([sub("cs_b", "cs_a", 1), root("cs_a", 5), sub("cs_x", "local_1", 2), sub("cs_c", "cs_a", 3)]);
    expect(trees.map(({ row, children }) => [row.sessionId, children.map((child) => child.sessionId)])).toEqual([
      ["cs_a", ["cs_b", "cs_c"]],
      ["cs_x", []],
    ]);
  });

  it("shows the tree as one drawer entry under its project, as new as its newest session, and loud when a child needs you", () => {
    const groups = drawerEntries([], {}, "folder", [sub("cs_b", "cs_a", 1, "needsYou"), root("cs_a", 30)]);
    const [entry] = groups.projects[0]!.entries;
    expect(groups.projects.map(({ name, entries }) => [name, keys(entries)])).toEqual([["api", ["cloud:cs_a"]]]);
    expect(entry).toMatchObject({ kind: "cloud", state: "needsYou", updatedAt: at(1) });
    expect(entry?.kind === "cloud" && entry.children.map((child) => child.sessionId)).toEqual(["cs_b"]);
    const sections = entrySections(allEntries([], {}, [sub("cs_b", "cs_a", 1), root("cs_a", 30)]), new Date(Date.UTC(2026, 10, 30, 12, 0)));
    expect(sections.flatMap(({ data }) => keys(data))).toEqual(["cloud:cs_a"]);
  });
});
