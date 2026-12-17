import { agentEntry, CoreError, type AgentAccessEntry, type ProviderKeySummary } from "@nexus/kit";
import { describe, expect, it } from "vitest";
import {
  cloudPayers, cloudProjectChoices, cloudSessionBody, cloudStartAttempt, cloudStartSources, cloudStartTarget, noRepoRefusal,
  shownCloudStartSource, unavailablePayer,
} from "./cloud-session-start";

const draft = {
  target: { kind: "project", projectId: "prj_1" },
  agent: "claude",
  model: "anthropic/model",
  prompt: "  Review the setup  ",
  title: "  Setup review  ",
  payer: "nexus",
} satisfies Parameters<typeof cloudSessionBody>[0];

describe("Cloud session requests", () => {
  it("sends the project id, trimmed title and payer", () => {
    expect(cloudSessionBody(draft)).toEqual({
      projectId: "prj_1", agent: "claude", model: "anthropic/model", prompt: "Review the setup",
      title: "Setup review", payer: "nexus",
    });
  });

  it("normalizes a typed repository and omits a blank title", () => {
    expect(cloudSessionBody({
      ...draft, title: " \t", target: { kind: "repository", manual: true, repo: " https://github.com/tools/cloud.git " },
    })).toEqual({ repo: "tools/cloud", agent: "claude", model: "anthropic/model", prompt: "Review the setup", payer: "nexus" });
  });

  it("reuses the key on retry and changes it for a different project, title or payer", () => {
    const attempt = cloudStartAttempt(cloudSessionBody(draft), null);
    expect(cloudStartAttempt(cloudSessionBody({ ...draft, title: "Setup review" }), attempt).id).toBe(attempt.id);
    expect(cloudStartAttempt(cloudSessionBody({ ...draft, target: { kind: "project", projectId: "prj_2" } }), attempt).id).not.toBe(attempt.id);
    expect(cloudStartAttempt(cloudSessionBody({ ...draft, title: "Another title" }), attempt).id).not.toBe(attempt.id);
    expect(cloudStartAttempt(cloudSessionBody({ ...draft, payer: "plan" }), attempt).id).not.toBe(attempt.id);
  });

  it("sends neither a repository nor a project for a start with no repository", () => {
    const body = cloudSessionBody({ ...draft, target: { kind: "none" } });
    expect(body).toEqual({ agent: "claude", model: "anthropic/model", prompt: "Review the setup", title: "Setup review", payer: "nexus" });
    const attempt = cloudStartAttempt(body, null);
    expect(cloudStartAttempt(cloudSessionBody(draft), attempt).id).not.toBe(attempt.id);
  });

  it("offers only Gateway projects with repositories", () => {
    expect(cloudProjectChoices([
      { id: "prj_1", name: "Cloud tools", repos: ["tools/cloud", "tools/runner"], errands: 0 },
      { name: "Assistant only", repos: [], errands: 1, link: { id: "prj_1", name: "Cloud tools" } },
      { id: "prj_2", name: "Empty", repos: [], errands: 0 },
    ])).toEqual([{ id: "prj_1", name: "Cloud tools" }]);
  });
});

describe("Cloud start sources", () => {
  const ids = (refused: boolean) => cloudStartSources(refused).map(({ id }) => id);

  it("offers No repository until Gateway refuses it", () => {
    expect(ids(false)).toEqual(["repository", "project", "none"]);
    expect(ids(true)).toEqual(["repository", "project"]);
  });

  it("shows a remembered choice while it is offered, else Repository", () => {
    expect(shownCloudStartSource("none", cloudStartSources(false))).toBe("none");
    expect(shownCloudStartSource("none", cloudStartSources(true))).toBe("repository");
    expect(shownCloudStartSource("project", cloudStartSources(true))).toBe("project");
    expect(shownCloudStartSource(undefined, cloudStartSources(false))).toBe("repository");
    expect(shownCloudStartSource("other", cloudStartSources(false))).toBe("repository");
  });

  it("needs a repository or project only for those sources", () => {
    const form = { repo: " ", manual: false, projectId: undefined };
    expect(cloudStartTarget({ ...form, source: "none" })).toEqual({ kind: "none" });
    expect(cloudStartTarget({ ...form, source: "repository" })).toBeUndefined();
    expect(cloudStartTarget({ ...form, source: "project" })).toBeUndefined();
    expect(cloudStartTarget({ ...form, source: "repository", repo: "tools/cloud" })).toEqual({ kind: "repository", repo: "tools/cloud", manual: false });
    expect(cloudStartTarget({ ...form, source: "project", projectId: "prj_1" })).toEqual({ kind: "project", projectId: "prj_1" });
  });
});

describe("No repository refusals", () => {
  const plain = cloudSessionBody({ ...draft, target: { kind: "none" } });

  it("reads Gateway's repository codes and a bare 400 or 422 as a refusal of a start with no repository", () => {
    expect(noRepoRefusal(new CoreError(400, "invalid repo", "invalid_repo"), plain)).toBe(true);
    expect(noRepoRefusal(new CoreError(400, "repo is required", "repo_required"), plain)).toBe(true);
    expect(noRepoRefusal(new CoreError(400, "repo is required"), plain)).toBe(true);
    expect(noRepoRefusal(new CoreError(422, "unprocessable", "invalid_request"), plain)).toBe(true);
  });

  it("ignores other errors and starts that name a repository or project", () => {
    expect(noRepoRefusal(new CoreError(400, "bad model", "invalid_model"), plain)).toBe(false);
    expect(noRepoRefusal(new CoreError(422, "key reused", "idempotency_key_reused"), plain)).toBe(false);
    expect(noRepoRefusal(new CoreError(403, "off", "cloud_not_enabled"), plain)).toBe(false);
    expect(noRepoRefusal(new CoreError(502, "provider", "cloud_provider_error"), plain)).toBe(false);
    expect(noRepoRefusal(new Error("offline"), plain)).toBe(false);
    expect(noRepoRefusal(new CoreError(400, "invalid repo", "invalid_repo"), cloudSessionBody(draft))).toBe(false);
    expect(noRepoRefusal(new CoreError(400, "invalid repo", "invalid_repo"),
      cloudSessionBody({ ...draft, target: { kind: "repository", repo: "tools/cloud", manual: false } }))).toBe(false);
  });
});

const claude = agentEntry(undefined, "claude");
const key: ProviderKeySummary = { provider: "anthropic", scope: "user", last4: "abcd", createdAt: "2026-01-01T00:00:00Z", state: "valid" };
const claudeAccess = { agent: "claude", entry: claude, subscriptions: true } satisfies Parameters<typeof cloudPayers>[0];

describe("Cloud payers", () => {
  it("uses the agent's preferred route and honors an available explicit choice", () => {
    expect(cloudPayers(claudeAccess)).toEqual({ choices: ["nexus", "plan"], payer: "plan" });
    expect(cloudPayers({ ...claudeAccess, entry: { ...claude, route: "gateway", from: "preference" } }).payer).toBe("nexus");
    expect(cloudPayers({ ...claudeAccess, picked: "nexus" }).payer).toBe("nexus");
  });

  it("keeps a plan pick that lost access and chooses no payer, never Nexus credits", () => {
    const unavailable: AgentAccessEntry = {
      ...claude, routes: claude.routes.map((route) => route.route === "subscription" ? { ...route, available: false } : route),
    };
    const blocked = { choices: ["nexus"], payer: undefined, unavailable: "plan" };
    expect(cloudPayers({ ...claudeAccess, picked: "plan", entry: unavailable })).toEqual(blocked);
    expect(cloudPayers({ ...claudeAccess, picked: "plan", subscriptions: false })).toEqual(blocked);
    // Gateway did not answer: the plan cannot be checked, so it is not replaced either.
    expect(cloudPayers({ agent: "claude", subscriptions: false, picked: "plan" })).toEqual(blocked);
    // The person picks the organization deliberately: that pick is honored.
    expect(cloudPayers({ ...claudeAccess, picked: "nexus", entry: unavailable })).toEqual({ choices: ["nexus"], payer: "nexus" });
  });

  it("keeps a saved plan preference that lost access and chooses no payer", () => {
    const preferred: AgentAccessEntry = { ...claude, route: "subscription", from: "preference", preference: "subscription" };
    const lost: AgentAccessEntry = {
      ...preferred, routes: preferred.routes.map((route) => route.route === "subscription" ? { ...route, available: false } : route),
    };
    expect(cloudPayers({ ...claudeAccess, entry: preferred })).toEqual({ choices: ["nexus", "plan"], payer: "plan" });
    expect(cloudPayers({ ...claudeAccess, entry: lost })).toEqual({ choices: ["nexus"], payer: undefined, unavailable: "plan" });
    expect(cloudPayers({ ...claudeAccess, entry: preferred, subscriptions: false })).toEqual({ choices: ["nexus"], payer: undefined, unavailable: "plan" });
    expect(cloudPayers({ ...claudeAccess, entry: lost, picked: "nexus" }).payer).toBe("nexus");
  });

  it("says why the start waits for a new pick", () => {
    expect(unavailablePayer("plan", true)).toBe("Your Claude plan isn't available right now. Choose who pays to start.");
    expect(unavailablePayer("key", false)).toBe("Your API key isn't usable right now, and nothing else can pay for this session.");
  });

  it("still falls back from a plan that was only the default, not chosen", () => {
    const unavailable: AgentAccessEntry = {
      ...claude, routes: claude.routes.map((route) => route.route === "subscription" ? { ...route, available: false } : route),
    };
    expect(cloudPayers({ ...claudeAccess, entry: unavailable })).toEqual({ choices: ["nexus"], payer: "nexus" });
  });

  it.each(["codex", "opencode"] as const)("does not offer a %s plan on Cloud", (agent) => {
    expect(cloudPayers({ agent, entry: agentEntry(undefined, agent), subscriptions: true })).toEqual({ choices: ["nexus"], payer: "nexus" });
  });

  it("offers a usable personal key for the agent's provider", () => {
    expect(cloudPayers({ ...claudeAccess, personalKey: key, picked: "key" })).toEqual({ choices: ["nexus", "plan", "key"], payer: "key" });
    const unavailable: ProviderKeySummary[] = [
      { ...key, provider: "openai" }, { ...key, state: "disabled" }, { ...key, scope: undefined },
    ];
    for (const personalKey of unavailable) {
      // A key pick that is no longer usable is kept, not replaced by the plan or Nexus credits.
      expect(cloudPayers({ ...claudeAccess, personalKey, picked: "key" })).toEqual({ choices: ["nexus", "plan"], payer: undefined, unavailable: "key" });
    }
  });

  it("omits the organization route when Gateway marks it unavailable", () => {
    const entry: AgentAccessEntry = {
      ...claude, routes: claude.routes.map((route) => route.route === "gateway" ? { ...route, available: false } : route),
    };
    expect(cloudPayers({ ...claudeAccess, entry })).toEqual({ choices: ["plan"], payer: "plan" });
    expect(cloudPayers({ ...claudeAccess, entry, subscriptions: false })).toEqual({ choices: [], payer: undefined });
  });

  it("keeps the default organization route when an older Gateway gives no access data", () => {
    expect(cloudPayers({ agent: "claude", subscriptions: false })).toEqual({ choices: ["nexus"], payer: "nexus" });
  });
});
