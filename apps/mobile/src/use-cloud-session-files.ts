import type { CloudSessionFile, CoreClient } from "@nexus/kit";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { sortedCloudFiles } from "@/cloud-session-files";

const EMPTY: readonly CloudSessionFile[] = [];

export function useCloudSessionFiles(core: CoreClient, sessionId: string | null | undefined, atRest: boolean) {
  const [list, setList] = useState<{ sessionId: string; files: CloudSessionFile[] }>();
  const request = useRef<AbortController | null>(null);
  const focused = useRef(false);
  const wasAtRest = useRef(atRest);
  const refresh = useCallback(() => {
    if (!focused.current || !sessionId) return;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    void core.cloudSessionFiles(sessionId, controller.signal).then((answer) => {
      if (!controller.signal.aborted) setList({ sessionId, files: sortedCloudFiles(answer) });
    }).catch(() => {
      // The session can still open if the file list is unavailable.
    });
  }, [core, sessionId]);

  useFocusEffect(useCallback(() => {
    focused.current = true;
    refresh();
    return () => {
      focused.current = false;
      request.current?.abort();
    };
  }, [refresh]));

  useEffect(() => {
    if (atRest && !wasAtRest.current) refresh();
    wasAtRest.current = atRest;
  }, [atRest, refresh]);

  return { files: list && list.sessionId === sessionId ? list.files : EMPTY, refresh };
}
