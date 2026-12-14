import { cloudEventsToOpened } from "@nexus/kit/cloud-session-helpers";
import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { Stack, useLocalSearchParams } from "expo-router";
import { useMemo } from "react";
import { useCore } from "@/auth";
import { CloudChangesScreen } from "@/cloud-changes-screen";
import { clientIdentity } from "@/connection-intent";
import { Blank } from "@/list";
import { sessionOutput } from "@/session-output";
import { useCloudSession } from "@/use-cloud-session";

export default function Changes() {
  const { id, thread, hasPull } = useLocalSearchParams<{ id: string; thread?: string; hasPull?: string }>();
  const core = useCore();
  return <>
    <Stack.Screen options={{ title: "Changes" }} />
    <SessionChanges key={`${clientIdentity(core)}:${id}:${thread ?? ""}`} id={id} thread={thread} hasPull={hasPull === "1"} />
  </>;
}

function SessionChanges({ id, thread, hasPull }: { id: string; thread?: string; hasPull: boolean }) {
  const core = useCore();
  const { row, session, page, error, refresh } = useCloudSession(core, id, thread);
  const { sessionId, machineId } = row ?? {};
  const threadId = !sessionId && thread ? thread : row?.threadId;
  const target = useMemo(() => machineId && threadId ? { sessionId: sessionId ?? null, machineId, threadId } : undefined, [sessionId, machineId, threadId]);
  const title = session?.title?.trim() || row?.title || "Cloud session";
  const { body, foundPull } = useMemo(() => {
    const { opened } = cloudEventsToOpened(page?.events ?? [], { threadId: threadId ?? undefined, title, repo: session?.repo });
    const timeline = syncedTimeline(opened);
    const output = sessionOutput(timeline);
    return {
      body: output.summary?.text ?? timeline.events.find((event) => event.kind === "user")?.text ?? "",
      foundPull: !!output.pr,
    };
  }, [page, threadId, title, session?.repo]);

  if (error) return <Blank title="Couldn’t open this session" body={error} action={{ label: "Retry", onPress: refresh }} />;
  if (!target && row && !row.live) return <Blank title="This session’s machine isn’t ready" action={{ label: "Retry", onPress: refresh }} />;
  if (!target) return <Blank title={session?.machine?.state === "starting" ? "Waking…" : "Loading changes…"} />;
  return <CloudChangesScreen key={`${target.machineId}:${target.threadId}`} core={core} target={target}
    title={title} body={body} hasPull={hasPull || foundPull} />;
}
