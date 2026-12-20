import {
  applyChanges,
  applyGeneration,
  applyReset,
  forgetNotes,
  forgetPurged,
  markAttempted,
  needsSnapshot,
  nextOp,
  settleOp,
  type MemoryScope,
  type ProjectMemoryClient,
  type ProjectMemoryState,
} from "@nexus/kit";

/**
 * One project's sync, as plain steps over a stored copy, so every branch runs in a unit test. Each step reads the
 * stored copy again after each network wait, then stores the next copy before it returns: the person's own edits, made
 * meanwhile, are never lost. One account and project runs one sync at a time (`runSerial`).
 */
export interface SyncIo {
  api: ProjectMemoryClient;
  projectId: string;
  load(): ProjectMemoryState;
  /** Keeps the copy; it throws when storage refuses, and the sync stops. */
  save(state: ProjectMemoryState): void;
  /** The access epoch: lost access bumps it, and a reset read before that is dropped. */
  epoch(): number;
  bumpEpoch(): void;
  now(): number;
  /** Ids and counts only, never a note's text. */
  log?(event: string, fields: Record<string, string | number>): void;
}

/** How a sync ended: caught up and drained, or a state of the whole memory the view shows. */
export type SyncResult = "synced" | "off" | "paused" | "forgotten" | "retry";

/** How many ops one sync sends at most; the next trigger sends the rest. */
const MAX_SENDS = 50;

/** One sync: the state first, then a reset or the changes, then the outbox, until it drains or must stop. */
export async function syncProject(io: SyncIo): Promise<SyncResult> {
  let reset = false;
  for (let round = 0; round < 3; round++) {
    const pulled = await pull(io, reset);
    if (pulled !== "synced") {
      if (pulled === "reset" && !reset) {
        reset = true;
        continue;
      }
      return pulled === "reset" ? "retry" : pulled;
    }
    const drained = await drain(io);
    if (drained !== "pull") return drained;
    // A write refused for a new generation: pull (a reset) before anything else goes.
    reset = true;
  }
  return "retry";
}

async function pull(io: SyncIo, forceReset: boolean): Promise<SyncResult | "reset"> {
  const state = await io.api.state(io.projectId);
  if (!state.ok) return scope(io, state.scope);
  forgetIfPurged(io, state.value.generation);
  if (!state.value.enabled) return "paused";
  const held = io.load();
  const resetNeeded =
    forceReset || held.held || needsSnapshot(held, io.now()) || held.generation !== state.value.generation || held.canWrite !== state.value.access.write;
  if (resetNeeded) {
    const epoch = io.epoch();
    // The reset's own state read can see a purge that landed since the first: its old notes go as soon as that read
    // answers, before any snapshot page, so a stalled snapshot never leaves purged text showing.
    const fresh = await io.api.reset(io.projectId, undefined, (generation) => forgetIfPurged(io, generation));
    if (!fresh.ok) return scope(io, fresh.scope);
    if (io.epoch() !== epoch) return "retry";
    io.save(applyReset(io.load(), fresh.value, io.now()));
    io.log?.("memory_reset", { project: io.projectId, notes: fresh.value.notes.length, changes: fresh.value.changes.length });
    return "synced";
  }
  const epoch = io.epoch();
  const changes = await io.api.pull(io.projectId, held.cursor!);
  if (!changes.ok) return scope(io, changes.scope);
  if (io.epoch() !== epoch) return "retry";
  const now = io.now();
  io.save(applyChanges(applyGeneration(io.load(), changes.value.generation, now), changes.value.events, changes.value.cursor, now));
  return "synced";
}

/** A generation other than the copy's is a purge, even while memory is off: its old notes go now, not at a reset. */
function forgetIfPurged(io: SyncIo, generation: number): void {
  const known = io.load().generation;
  if (known === null || known === generation) return;
  io.save(forgetPurged(io.load(), null, io.now()));
  io.log?.("memory_purged", { project: io.projectId });
}

async function drain(io: SyncIo): Promise<SyncResult | "pull"> {
  for (let sent = 0; sent < MAX_SENDS; sent++) {
    const next = nextOp(io.load(), io.now());
    io.save(next.state);
    const op = next.op;
    if (!op) return "synced";
    // Stored as tried before it goes: from now on the op never changes, and a retry sends the same request.
    io.save(markAttempted(io.load(), op.opId));
    const epoch = io.epoch();
    const result = await io.api.send(io.projectId, op);
    // Access was lost while it went: the copy is held. The op stays tried, and the next reset reconciles it.
    if (io.epoch() !== epoch) return "retry";
    if (result.kind === "scope") {
      const ended = await scope(io, result.scope);
      return ended === "reset" ? "pull" : ended;
    }
    io.save(settleOp(io.load(), op.opId, result.outcome, io.now()));
    io.log?.("memory_op", { project: io.projectId, op: op.opId, kind: op.kind, outcome: result.outcome.kind });
    if (result.pull) return "pull";
  }
  return "synced";
}

async function scope(io: SyncIo, kind: MemoryScope): Promise<SyncResult | "reset"> {
  if (kind === "forget") {
    io.bumpEpoch();
    io.save(forgetNotes(io.load()));
    io.log?.("memory_forget", { project: io.projectId });
    return "forgotten";
  }
  if (kind === "purged") {
    // The memory was purged: its old notes go now, and each waiting change goes to review. A reset follows; if it
    // fails, the notes stay forgotten.
    io.save(forgetPurged(io.load(), null, io.now()));
    io.log?.("memory_purged", { project: io.projectId });
    return "reset";
  }
  return kind;
}

const running = new Map<string, Promise<unknown>>();

/** Runs `task` after every task already queued under `key`: one sync per account and project at a time. */
export function runSerial<T>(key: string, task: () => Promise<T>): Promise<T> {
  const before = running.get(key) ?? Promise.resolve();
  const next = before.then(task, task);
  const settled = next.catch(() => undefined);
  running.set(key, settled);
  void settled.then(() => {
    if (running.get(key) === settled) running.delete(key);
  });
  return next;
}
