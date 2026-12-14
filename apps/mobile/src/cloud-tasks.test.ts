import { expect, it } from "vitest";
import { CloudTaskLog, taskDuration, taskStatus } from "./cloud-tasks";

it("lists only background commands and keeps the command, duration and exit code across updates", () => {
  const log = new CloudTaskLog();
  log.add({ at: 1000, event: { kind: "tool", id: "call", name: "Bash", input: { command: "npm test" } } });
  log.add({ at: 2000, event: {
    kind: "task", taskId: "shell", toolUseId: "call", taskType: "local_bash", status: "running", description: "Run tests",
  } });
  log.add({ at: 2000, event: { kind: "task", taskId: "agent", taskType: "local_agent", status: "running", detail: { backgrounded: true } } });
  expect(log.tasks()).toEqual([]);

  log.add({ at: 3000, event: { kind: "backgroundTasks", tasks: [{ taskId: "shell", taskType: "local_bash" }] } });
  expect(log.tasks()).toMatchObject([{ command: "npm test", startedAt: 1000, status: "running" }]);
  log.add({ at: 5000, event: { kind: "backgroundTasks", tasks: [] } });
  log.add({ at: 5100, event: {
    kind: "task", taskId: "shell", status: "failed", durationMs: 3900, description: "Background command failed (exit code 1)",
  } });

  const task = log.taskForCall("call");
  expect(task).toMatchObject({ command: "npm test", status: "failed" });
  if (!task) throw new Error("Missing task for Bash call.");
  expect(taskStatus(task)).toBe("Exited 1");
  expect(taskDuration(task, 9000)).toBe(3900);
  expect(log.taskForCall("unrelated")).toBeUndefined();
});

it("links an output tool by its explicit task id and retains the output recorded in the log", () => {
  const log = new CloudTaskLog();
  log.add({ at: 1000, event: { kind: "backgroundTasks", tasks: [
    { taskId: "b1", taskType: "local_bash", description: "npm test" },
  ] } });
  log.add({ at: 2000, event: { kind: "tool", id: "read", name: "TaskOutput", input: { task_id: "b1" } } });
  log.add({ at: 3000, event: { kind: "toolResult", id: "read", output: "Tests passed\n", truncated: false, isError: false } });
  log.add({ at: 3000, event: { kind: "task", taskId: "b1", status: "completed" } });

  const task = log.taskForCall("read");
  if (!task) throw new Error("Missing task for output tool.");
  expect(taskStatus(task)).toBe("Exited 0");
  expect(log.output(task)).toEqual({ output: "Tests passed\n", truncated: false });
  expect(taskDuration(task, 8000)).toBe(2000);
});

it("ignores a late end from an older run and does not reuse its output", () => {
  const log = new CloudTaskLog();
  log.add({ at: 1000, event: { kind: "task", taskId: "b1", taskType: "local_bash", status: "running", detail: { runId: "one", backgrounded: true } } });
  log.add({ at: 2000, event: { kind: "tool", id: "read", name: "BashOutput", input: { bash_id: "b1" } } });
  log.add({ at: 3000, event: { kind: "toolResult", id: "read", output: "Old output" } });
  log.add({ at: 4000, event: { kind: "task", taskId: "b1", status: "completed", detail: { runId: "one" } } });
  log.add({ at: 5000, event: { kind: "task", taskId: "b1", status: "running", detail: { runId: "two" } } });
  log.add({ at: 6000, event: { kind: "task", taskId: "b1", status: "completed", detail: { runId: "one" } } });

  const task = log.tasks()[0];
  if (!task) throw new Error("Missing background task.");
  expect(task).toMatchObject({ status: "running", startedAt: 5000 });
  expect(log.output(task)).toBeUndefined();
});
