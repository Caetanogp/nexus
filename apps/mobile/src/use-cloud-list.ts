/**
 * The cloud sessions the lists show apart from the served ones (`cloud-store.ts`). Once Gateway's session server serves
 * the person's cloud sessions, they are in the one session list as a computer's are, so this list is not read and shows
 * none. Before that (an end-to-end organization, the server or Remote control off), it shows the cloud sessions the
 * server does not list.
 */
import type { CoreClient } from "@nexus/kit";
import { useMemo } from "react";
import { useCloud } from "./cloud-store";
import { unservedCloudRows } from "./server-sessions";
import { useServedCloud } from "./use-session-server";

const noRead = () => undefined;

export function useCloudList(core: CoreClient, enabled: boolean): ReturnType<typeof useCloud> {
  const served = useServedCloud();
  const cloud = useCloud(core, enabled && !served.all);
  const rows = useMemo(() => unservedCloudRows(cloud.rows, served), [cloud.rows, served]);
  if (!served.all) return { ...cloud, rows };
  // A failed read from before the server served them says nothing about the list now.
  const { error: _unread, ...view } = cloud;
  return { ...view, rows, hasMore: false, loading: false, loadingMore: false, refresh: noRead, loadMore: noRead };
}
