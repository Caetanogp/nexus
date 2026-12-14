import { useEffect, useRef, useState } from "react";
import { AppState } from "react-native";
import { cloudError } from "./cloud-sessions";

export function useSideChatRead<T>(read: (held?: T) => Promise<T>, interval: number) {
  const [data, setData] = useState<T>();
  const [problem, setProblem] = useState<string>();
  const retry = useRef<() => void>(undefined);

  useEffect(() => {
    let held: T | undefined;
    let active = true;
    let running = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      if (!active || running || AppState.currentState !== "active") return;
      clearTimeout(timer);
      running = true;
      setProblem(undefined);
      try {
        held = await read(held);
        if (!active) return;
        setData(held);
        if (AppState.currentState === "active") timer = setTimeout(() => void poll(), interval);
      } catch (error) {
        if (active) setProblem(cloudError(error, "session"));
      } finally {
        running = false;
      }
    };
    retry.current = () => { void poll(); };
    const listener = AppState.addEventListener("change", (state) => {
      if (state === "active") void poll();
      else clearTimeout(timer);
    });
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
      listener.remove();
    };
  }, [read, interval]);

  return { data, problem, retry: () => retry.current?.() };
}

export function useSideChatAction<Action extends string>() {
  const [busy, setBusy] = useState<Action>();
  const [problem, setProblem] = useState<string>();
  const running = useRef(false);
  const run = async (action: Action, work: () => Promise<void>) => {
    if (running.current) return;
    running.current = true;
    setBusy(action);
    setProblem(undefined);
    try {
      await work();
    } catch (error) {
      setProblem(cloudError(error, "session"));
    } finally {
      running.current = false;
      setBusy(undefined);
    }
  };
  return { busy, problem, run };
}
