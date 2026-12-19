import type { CoreClient } from "@nexus/kit";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { codeControlSession, deliveryPending } from "./code-control";
import { commandModels, modelChangeNote, type CommandModels } from "./command-model";
import { useComputerSession, useOptionalComputerState } from "./computers";

type Reader = Parameters<typeof codeControlSession>[2];

/** A session's model, changed by a `model` command: its runner applies it, in a terminal or in the desktop app. */
export interface CommandModel {
  current: string | null;
  choices: CommandModels | undefined;
  /** The session takes commands now, and none waits. */
  ready: boolean;
  /** What a change also does, said before the person picks. */
  note: string | undefined;
  pick: (model: string) => void;
}

/**
 * The model for a session whose computer's settings say nothing about it: `enabled` once they do not. The models are
 * the computer's offers for the session's agent, read once.
 */
export function useCommandModel({ core, threadId, reader, computerId, agent, current, enabled }: {
  core: CoreClient; threadId: string; reader: Reader | undefined; computerId: string; agent: string | null; current: string | null; enabled: boolean;
}): CommandModel | undefined {
  const offers = useComputerSession(enabled ? computerId : "");
  const state = useOptionalComputerState(offers.session);
  const asked = useRef<object | undefined>(undefined);
  useEffect(() => {
    if (!offers.session || !state.loaded || asked.current === offers.session) return;
    asked.current = offers.session;
    void offers.session.describe();
  }, [offers.session, state.loaded]);
  const control = reader && enabled ? codeControlSession(core, threadId, reader) : undefined;
  const snapshot = useSyncExternalStore(control?.subscribe ?? noSubscribe, control?.snapshot ?? noSnapshot, control?.snapshot ?? noSnapshot);
  if (!control || !snapshot) return undefined;
  return {
    current,
    choices: state.agents.length ? commandModels(agent, current, state.agents) : agent === "antigravity" ? commandModels(agent, current, []) : undefined,
    ready: snapshot.control.kind === "ready" && !deliveryPending(snapshot.delivery),
    note: modelChangeNote(agent),
    pick: (model) => void control.submit({ kind: "model", model }),
  };
}

const noSubscribe = () => () => {};
const noSnapshot = () => undefined;
