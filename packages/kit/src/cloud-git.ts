import type { CloudRelay } from "./cloud-relay";

// The phone's subset of the Git calls in nexus-workbench/contract.ts.
type GitState = {
  branch: string | null;
  uncommitted: { files: number } | null;
  repos: unknown[] | null;
  upstream: { ahead: number; behind: number } | null;
  base: { name: string } | null;
};

type Changes = { diff: string; truncated: boolean };
type DiffSource = { kind: "branch" } | { kind: "commit"; id: string } | { kind: "uncommitted" };
type DiffTargets = { base: string | null; commits: { short: string }[] };

type GitCalls = {
  wb_git_state: { args: { threadId: string; repo?: string }; result: GitState };
  wb_changes: { args: { threadId: string; turn: number | null }; result: Changes };
  wb_changed_turns: { args: { threadId: string }; result: number[] };
  wb_diff: { args: { threadId: string; source: DiffSource }; result: Changes };
  wb_diff_targets: { args: { threadId: string }; result: DiffTargets };
  wb_commit: { args: { threadId: string; repo?: string; message: string; push: boolean }; result: GitState };
  wb_pull_request: {
    args: { threadId: string; title: string; body: string };
    result: { worktree: { pullRequest: string | null } | null };
  };
};

// The host allows five minutes for a push and another minute for GitHub's CLI.
const RELAY_GIT_WRITE_MS = 7 * 60_000;

function gitCall<Name extends keyof GitCalls>(name: Name, timeoutMs?: number) {
  return (relay: CloudRelay, args: GitCalls[Name]["args"]) =>
    relay.call(name, args, timeoutMs) as Promise<GitCalls[Name]["result"]>;
}

export const relayGitState = gitCall("wb_git_state");
export const relayChanges = gitCall("wb_changes");
export const relayChangedTurns = gitCall("wb_changed_turns");
export const relayDiff = gitCall("wb_diff");
export const relayDiffTargets = gitCall("wb_diff_targets");
export const relayCommit = gitCall("wb_commit", RELAY_GIT_WRITE_MS);
export const relayPullRequest = gitCall("wb_pull_request", RELAY_GIT_WRITE_MS);
