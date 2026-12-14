import { stripAnsi } from "@nexus/kit/ansi";
import type { CloudSteer, SteerTarget } from "./cloud-steer";

type TaskHost = Pick<CloudSteer, "taskEvents" | "taskOutput" | "stopTask">;
export type TaskOutput = Pick<Awaited<ReturnType<TaskHost["taskOutput"]>>, "output" | "truncated">;
type TaskStatus = "running" | "completed" | "failed" | "stopped" | "ended";

export interface CloudTask {
  id: string;
  toolUseId?: string;
  command: string;
  status: TaskStatus;
  startedAt: number;
  endedAt?: number;
  durationMs?: number;
  exitCode?: number;
  runId?: string;
}

type Fields = Record<string, unknown>;
type TaskEvent = { at: number; event: object };
type Shell = CloudTask & { background: boolean };
type Call = { command: string; at: number; background: boolean } | { reads: string };

function fields(value: unknown): Fields {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Fields : {};
}

function words(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value : undefined;
}

export function taskStatus(task: CloudTask): string {
  if (task.exitCode !== undefined) return `Exited ${task.exitCode}`;
  switch (task.status) {
    case "running": return "Running";
    case "completed": return "Exited 0";
    case "failed": return "Failed";
    case "stopped": return "Stopped";
    case "ended": return "Ended";
  }
}

export function taskDuration(task: CloudTask, now: number): number {
  return task.durationMs ?? (task.endedAt ?? now) - task.startedAt;
}

/** The thread log's background shell tasks, including tasks whose start and end arrive in different reads. */
export class CloudTaskLog {
  private readonly shells = new Map<string, Shell>();
  private readonly calls = new Map<string, Call>();
  private readonly links = new Map<string, string>();
  private readonly recorded = new Map<string, TaskOutput>();
  private listed = new Set<string>();

  add({ event, at }: TaskEvent): void {
    const e = fields(event);
    if (e.kind === "tool") {
      const id = words(e.id);
      if (!id) return;
      const input = fields(e.input);
      if (e.name === "Bash") {
        this.calls.set(id, { command: words(input.command) ?? "", at, background: input.run_in_background === true });
      } else if (e.name === "BashOutput" || e.name === "TaskOutput") {
        const reads = words(input.bash_id) ?? words(input.shell_id) ?? words(input.task_id);
        if (reads) this.calls.set(id, { reads });
      }
    } else if (e.kind === "toolResult") {
      const id = words(e.id);
      const call = id ? this.calls.get(id) : undefined;
      if (call && "reads" in call && e.isError !== true && typeof e.output === "string") {
        this.recorded.set(call.reads, { output: stripAnsi(e.output), truncated: e.truncated === true });
      }
    } else if (e.kind === "task") {
      this.report(e, at);
    } else if (e.kind === "backgroundTasks" && Array.isArray(e.tasks)) {
      this.list(e.tasks, at);
    }
  }

  tasks(): CloudTask[] {
    return [...this.shells.values()].filter((task) => task.background).sort((a, b) => b.startedAt - a.startedAt);
  }

  taskForCall(id: string): CloudTask | undefined {
    const call = this.calls.get(id);
    const taskId = call && "reads" in call ? call.reads : this.links.get(id);
    const task = taskId ? this.shells.get(taskId) : undefined;
    return task?.background ? task : undefined;
  }

  output(task: CloudTask): TaskOutput | undefined {
    return this.recorded.get(task.id);
  }

  private report(e: Fields, at: number): void {
    const id = words(e.taskId);
    const status = e.status;
    if (!id || (status !== "running" && status !== "completed" && status !== "failed" && status !== "stopped")) return;
    const previous = this.shells.get(id);
    const toolUseId = words(e.toolUseId) ?? previous?.toolUseId;
    const call = toolUseId ? this.calls.get(toolUseId) : undefined;
    const bash = call && "command" in call ? call : undefined;
    if (!previous && e.taskType !== "local_bash" && !bash) return;
    const detail = fields(e.detail);
    const runId = words(detail.runId) ?? previous?.runId;
    const newRun = previous?.runId !== undefined && runId !== previous.runId;
    if (newRun && (status !== "running" || detail.progress === true)) return;
    if (detail.progress === true && previous?.status !== "running") return;
    if (status === "running" && previous?.endedAt !== undefined && !newRun) return;
    if (newRun) this.recorded.delete(id);

    const description = words(e.description);
    const exit = status !== "running" && description?.match(/\(exit code (-?\d+)\)\s*$/i);
    const endedAt = status === "running" ? undefined : previous?.endedAt ?? at;
    const command = words(bash?.command) ?? previous?.command ?? (status === "running" ? description : undefined) ?? "Background command";
    this.shells.set(id, {
      id, toolUseId, command, status, runId, endedAt,
      startedAt: newRun ? at : Math.min(previous?.startedAt ?? at, bash?.at ?? at),
      background: detail.backgrounded === true || previous?.background === true || bash?.background === true,
      durationMs: typeof e.durationMs === "number" ? e.durationMs : newRun ? undefined : previous?.durationMs,
      exitCode: exit ? Number(exit[1]) : newRun ? undefined : previous?.exitCode,
    });
    if (toolUseId) this.links.set(toolUseId, id);
  }

  private list(entries: unknown[], at: number): void {
    const next = new Set<string>();
    for (const entry of entries) {
      const e = fields(entry);
      const id = words(e.taskId);
      if (!id) continue;
      next.add(id);
      const previous = this.shells.get(id);
      if (previous) this.shells.set(id, { ...previous, background: true });
      else if (e.taskType === "local_bash") {
        this.shells.set(id, { id, command: words(e.description) ?? "Background command", status: "running", startedAt: at, background: true });
      }
    }
    for (const id of this.listed) {
      const task = this.shells.get(id);
      if (task?.status === "running" && !next.has(id)) this.shells.set(id, { ...task, status: "ended", endedAt: at });
    }
    this.listed = next;
  }
}

/** Reads the host's log after the last event held. Shares the session's wake and relay with the composer. */
export class CloudTasks {
  private readonly log = new CloudTaskLog();
  private afterSeq = 0;
  private reading?: Promise<CloudTaskLog>;
  private readonly outputs = new Map<string, Promise<TaskOutput>>();

  constructor(private readonly host: TaskHost, private readonly target: SteerTarget) {}

  read(): Promise<CloudTaskLog> {
    this.reading ??= this.host.taskEvents(this.target, this.afterSeq).then((events) => {
      for (const event of events) {
        if (event.threadId !== this.target.threadId || event.seq <= this.afterSeq) continue;
        this.log.add(event);
        this.afterSeq = event.seq;
      }
      return this.log;
    }).finally(() => { this.reading = undefined; });
    return this.reading;
  }

  output(taskId: string): Promise<TaskOutput> {
    const pending = this.outputs.get(taskId);
    if (pending) return pending;
    const read = this.host.taskOutput(this.target, taskId).then((result) => ({
      output: stripAnsi(result.output), truncated: result.truncated,
    })).finally(() => { this.outputs.delete(taskId); });
    this.outputs.set(taskId, read);
    return read;
  }

  async stop(taskId: string): Promise<CloudTaskLog> {
    await this.host.stopTask(this.target, taskId);
    await this.reading?.catch(() => undefined);
    return this.read();
  }
}
