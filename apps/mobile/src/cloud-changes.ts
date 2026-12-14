import { relayChangedTurns, relayChanges, relayDiff, relayDiffTargets, relayGitState, type CloudRelay } from "@nexus/kit/cloud-relay";
import { parseUnifiedDiff } from "@nexus/kit/unified-diff";

export async function readCloudChanges(relay: CloudRelay, threadId: string) {
  const [git, turns, targets] = await Promise.all([
    relayGitState(relay, { threadId }),
    relayChangedTurns(relay, { threadId }),
    relayDiffTargets(relay, { threadId }),
  ]);
  const patch = turns.length
    ? await relayChanges(relay, { threadId, turn: null })
    : git.repos === null
      ? await relayDiff(relay, { threadId, source: { kind: "uncommitted" } })
      : { diff: "", truncated: false };
  return { git, targets, files: parseUnifiedDiff(patch.diff), truncated: patch.truncated };
}
