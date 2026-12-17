import { agentConfiguredProvider, CoreError, newIdempotencyKey, routeOf, type AgentAccessEntry, type AgentProject, type CreateSession, type ProviderKeySummary, type SessionPayer } from "@nexus/kit";
import { normalizeRepoInput, type CloudSessionAgent } from "@nexus/kit/cloud-session-helpers";
import { agentSetupAvailable } from "./agent-steps";

/** A session with no repository sends neither `repo` nor `projectId`: its machine starts with an empty workspace. */
export type CloudStartTarget =
  | { kind: "repository"; repo: string; manual: boolean }
  | { kind: "project"; projectId: string }
  | { kind: "none" };

export type CloudStartSource = CloudStartTarget["kind"];

const SOURCES: readonly { id: CloudStartSource; label: string }[] = [
  { id: "repository", label: "Repository" },
  { id: "project", label: "Project" },
  { id: "none", label: "No repository" },
];

/** The "Start from" choices. After Gateway refused a start with no repository, that choice is gone. */
export function cloudStartSources(noRepoRefused: boolean): readonly { id: CloudStartSource; label: string }[] {
  return noRepoRefused ? SOURCES.filter(({ id }) => id !== "none") : SOURCES;
}

/** The choice to show: `choice` while it is offered, else Repository. */
export function shownCloudStartSource(choice: string | undefined, sources: readonly { id: CloudStartSource }[]): CloudStartSource {
  return sources.find(({ id }) => id === choice)?.id ?? "repository";
}

/** What the form starts from, or undefined while the chosen source has nothing picked. */
export function cloudStartTarget({ source, repo, manual, projectId }: {
  source: CloudStartSource;
  repo: string;
  manual: boolean;
  projectId: string | undefined;
}): CloudStartTarget | undefined {
  switch (source) {
    case "repository": return repo.trim() ? { kind: source, repo, manual } : undefined;
    case "project": return projectId ? { kind: source, projectId } : undefined;
    case "none": return { kind: source };
  }
}

export const NO_REPO_UNAVAILABLE = "Sessions without a repository aren't available here.";

/** Codes of a 400 or 422 from `POST /v1/sessions` that name a field other than the repository. */
const OTHER_FIELD_CODES: ReadonlySet<string> = new Set([
  "invalid_agent", "invalid_model", "model_required", "unknown_model", "model_coming_soon", "unsupported_cloud_model",
  "agent_model_mismatch", "invalid_prompt", "invalid_started_by", "idempotency_key_required", "idempotency_key_reused",
  "project_id_unsupported", "payer_unsupported",
]);

/**
 * Whether Gateway refused `body` for having no repository. The contract has no code for this refusal: a Gateway that
 * needs a repository answers `invalid_repo` (or `repo_required`). A 400 or 422 that names no other field counts too.
 */
export function noRepoRefusal(error: unknown, body: CreateSession): boolean {
  if (!(error instanceof CoreError) || body.repo !== undefined || body.projectId !== undefined) return false;
  if (error.code === "invalid_repo" || error.code === "repo_required") return true;
  return (error.status === 400 || error.status === 422) && !OTHER_FIELD_CODES.has(error.code ?? "");
}

export function cloudSessionBody({ target, agent, model, prompt, title, payer }: {
  target: CloudStartTarget;
  agent: CloudSessionAgent;
  model: string;
  prompt: string;
  title: string;
  payer: SessionPayer;
}): CreateSession {
  const trimmed = title.trim();
  const details = { agent, model, prompt: prompt.trim(), ...(trimmed ? { title: trimmed } : {}), payer };
  switch (target.kind) {
    case "repository": return { repo: target.manual ? normalizeRepoInput(target.repo) : target.repo, ...details };
    case "project": return { projectId: target.projectId, ...details };
    case "none": return details;
  }
}

export type CloudStartAttempt = { signature: string; id: string };

export function cloudStartAttempt(body: CreateSession, last: CloudStartAttempt | null): CloudStartAttempt {
  const signature = JSON.stringify(body);
  return last?.signature === signature ? last : { signature, id: newIdempotencyKey() };
}

export type CloudProject = { id: string; name: string };

export function cloudProjectChoices(projects: readonly AgentProject[]): CloudProject[] {
  // A Cloud project needs a Gateway id and a repository to clone.
  return projects.flatMap(({ id, name, repos }) => id && repos.length ? [{ id, name }] : []);
}

export function cloudPayers({ agent, entry, subscriptions, personalKey, picked }: {
  agent: CloudSessionAgent;
  entry?: AgentAccessEntry;
  subscriptions: boolean;
  personalKey?: ProviderKeySummary;
  picked?: SessionPayer;
}): { choices: SessionPayer[]; payer: SessionPayer | undefined; unavailable?: SessionPayer } {
  const gateway = entry && routeOf(entry, "gateway");
  const choices: SessionPayer[] = [];
  // OpenCode's configured provider is Nexus on Cloud, even though it has no Gateway route in agent access.
  if (agentConfiguredProvider(agent) || gateway?.available !== false) choices.push("nexus");
  // Desktop Cloud cannot use Codex or OpenCode on a subscription.
  if (agent === "claude" && entry && agentSetupAvailable(entry, "subscription", subscriptions)) choices.push("plan");
  if (personalKey?.scope === "user" && personalKey.provider === gateway?.provider && !personalKey.unused &&
      (personalKey.state === undefined || personalKey.state === "valid")) choices.push("key");

  // The person's own choice: a pick on this form, else a saved plan preference for an agent Cloud can run on a plan.
  // When it is no longer offered (plan access lost, key disabled), no payer is chosen: the start waits for a new pick
  // and never moves to another payer, such as Nexus credits, on its own. Only a default route falls back.
  const chosen = picked ?? (agent === "claude" && entry?.from === "preference" && entry.route === "subscription" ? "plan" : undefined);
  if (chosen) return choices.includes(chosen) ? { choices, payer: chosen } : { choices, payer: undefined, unavailable: chosen };
  const preferred = entry?.route === "subscription" && choices.includes("plan") ? "plan" : choices[0];
  return { choices, payer: preferred };
}

/** Why the start waits when the person's payer is no longer offered, and what to do. */
export function unavailablePayer(payer: SessionPayer, others: boolean): string {
  const what = payer === "plan" ? "Your Claude plan isn't available right now" : payer === "key" ? "Your API key isn't usable right now" : "Your organization can't pay for this session right now";
  return others ? `${what}. Choose who pays to start.` : `${what}, and nothing else can pay for this session.`;
}
