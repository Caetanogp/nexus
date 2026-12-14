import type { OpenedEvent } from "@nexus/kit/synced-sessions";
import { useEffect, useMemo, useRef, useState } from "react";
import { AppState, Keyboard } from "react-native";
import { cloudError } from "./cloud-sessions";
import type { CloudSteer, SteerTarget } from "./cloud-steer";
import { CloudTaskLog, CloudTasks, type CloudTask, type TaskOutput } from "./cloud-tasks";
import { haptic } from "./haptics";

type SheetView = { kind: "list" } | { kind: "output"; id: string };

function runKey(task: CloudTask): string {
  return JSON.stringify([task.id, task.runId ?? task.startedAt]);
}

export function useCloudTasks({ steer, target, online, visible, pollCount, history, refresh }: {
  steer: CloudSteer; target?: SteerTarget; online: boolean; visible: boolean; pollCount: number;
  history: readonly OpenedEvent[]; refresh: () => void;
}) {
  const { sessionId = null, machineId, threadId } = target ?? {};
  const reader = useMemo(() => machineId && threadId ? new CloudTasks(steer, { sessionId, machineId, threadId }) : null,
    [steer, sessionId, machineId, threadId]);
  const saved = useMemo(() => {
    const log = new CloudTaskLog();
    for (const event of history) if (event.state === "open") log.add(event);
    return log;
  }, [history]);
  const [snapshot, setSnapshot] = useState<{ reader: CloudTasks; log: CloudTaskLog }>();
  const log = snapshot?.reader === reader ? snapshot.log : saved;
  const tasks = log.tasks();
  const [sheet, setSheet] = useState<{ reader: CloudTasks; view: SheetView }>();
  const activeView = useRef<SheetView | undefined>(undefined);
  const sheetView = visible && sheet?.reader === reader ? sheet.view : undefined;
  const open = !!sheetView;
  const selected = sheetView?.kind === "output" ? tasks.find((task) => task.id === sheetView.id) : undefined;
  const selectedKey = selected ? runKey(selected) : undefined;
  const runningId = selected?.status === "running" ? selected.id : undefined;
  const [listError, setListError] = useState("");
  const [outputState, setOutputState] = useState<{ reader: CloudTasks; key: string; error: string }>();
  const [stopState, setStopState] = useState<{ reader: CloudTasks; key: string; pending: boolean; error: string }>();
  const stopping = useRef(false);

  const [tails, setTails] = useState<{ reader: CloudTasks; byRun: Map<string, TaskOutput> }>();
  const liveOutput = selectedKey && tails?.reader === reader ? tails.byRun.get(selectedKey) : undefined;
  const output = liveOutput ?? (selected && log.output(selected));
  const canRead = visible && online;
  const tick = online ? pollCount : 0;

  useEffect(() => {
    if (!reader || !canRead || AppState.currentState !== "active") return;
    let current = true;
    reader.read().then((log) => {
      if (!current) return;
      setSnapshot({ reader, log });
      setListError("");
    }, (error: unknown) => {
      if (current) setListError(cloudError(error, "session"));
    });
    return () => { current = false; };
  }, [reader, canRead, tick]);

  useEffect(() => {
    if (!reader || !runningId || !selectedKey || AppState.currentState !== "active") return;
    let current = true;
    reader.output(runningId).then((output) => {
      if (!current) return;
      setTails((held) => ({ reader, byRun: new Map(held?.reader === reader ? held.byRun : undefined).set(selectedKey, output) }));
      setOutputState(undefined);
    }, (error: unknown) => {
      if (current) setOutputState({ reader, key: selectedKey, error: cloudError(error, "session") });
    });
    return () => { current = false; };
  }, [reader, runningId, selectedKey, tick]);

  const show = (view: SheetView) => {
    if (!reader) return;
    Keyboard.dismiss();
    haptic("tap");
    if (!activeView.current && !online) {
      reader.read().then((log) => {
        setSnapshot({ reader, log });
        setListError("");
      }, (error: unknown) => setListError(cloudError(error, "session")));
    }
    activeView.current = view;
    setSheet({ reader, view });
    setOutputState(undefined);
  };
  const close = () => {
    activeView.current = undefined;
    setSheet(undefined);
  };
  const taskOutput = (toolUseId: string) => {
    const task = log.taskForCall(toolUseId);
    if (!reader || !task) return undefined;
    const cached = tails?.reader === reader ? tails.byRun.get(runKey(task)) : undefined;
    const output = cached ?? log.output(task);
    if (task.status !== "running" && (!output || output.truncated)) return undefined;
    return () => show({ kind: "output", id: task.id });
  };
  const stop = async () => {
    if (!reader || !open || !runningId || !selectedKey || stopping.current ||
      activeView.current?.kind !== "output" || activeView.current.id !== runningId) return;
    stopping.current = true;
    setStopState({ reader, key: selectedKey, pending: true, error: "" });
    try {
      const log = await reader.stop(runningId);
      setSnapshot({ reader, log });
      haptic("success");
      refresh();
    } catch (error) {
      setStopState({ reader, key: selectedKey, pending: false, error: cloudError(error, "session") });
      haptic("error");
    } finally {
      stopping.current = false;
    }
  };

  const selectedStop = stopState?.reader === reader && stopState.key === selectedKey ? stopState : undefined;
  const outputError = outputState?.reader === reader && outputState.key === selectedKey ? outputState.error : "";
  return {
    tasks, open, selected, output, listError, outputError: runningId ? selectedStop?.error || outputError : "",
    stopping: selected?.status === "running" && !!selectedStop?.pending,
    show, close, taskOutput, stop,
  };
}
