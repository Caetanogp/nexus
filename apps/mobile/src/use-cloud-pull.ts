import type { CoreClient } from "@nexus/kit";
import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import { useStored } from "@/auth";
import type { SteerTarget } from "@/cloud-steer";
import type { PullRequest } from "@/session-output";

// The host saves the link on its thread. It does not add an event to the phone's transcript.
const opened = new WeakMap<CoreClient, Map<string, PullRequest>>();

export function useCloudPull(core: CoreClient, target: SteerTarget | undefined) {
  const key = target?.machineId && target.threadId ? `${target.machineId}:${target.threadId}` : "";
  const cache = useStored<PullRequest>("cache", `cloud-pull:${key}`);
  const [held, setHeld] = useState<{ key: string; pull: PullRequest | undefined }>();
  useFocusEffect(useCallback(() => {
    if (key) setHeld({ key, pull: opened.get(core)?.get(key) ?? cache.load() });
  }, [core, key, cache]));

  const remember = (pull: PullRequest) => {
    if (!key) return;
    const links = opened.get(core) ?? new Map<string, PullRequest>();
    links.set(key, pull);
    opened.set(core, links);
    cache.save(pull);
    setHeld({ key, pull });
  };
  return { pull: held?.key === key ? held.pull : undefined, remember };
}
