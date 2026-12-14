import type { LinkedRepositorySummary } from "@nexus/kit";

type Repository = Pick<LinkedRepositorySummary, "fullName" | "private">;
const MAX_RECENT_REPOSITORIES = 5;

export function rememberCloudRepo(recents: readonly string[], fullName: string): string[] {
  const names = new Map<string, string>();
  for (const name of [fullName, ...recents]) {
    const key = name.toLowerCase();
    if (!names.has(key)) names.set(key, name);
    if (names.size === MAX_RECENT_REPOSITORIES) break;
  }
  return [...names.values()];
}

export function cloudRepoChoices(repositories: readonly Repository[], recents: readonly string[], query: string): Repository[] {
  const words = query.toLowerCase().match(/\S+/g) ?? [];
  const matches = new Map<string, Repository>();
  for (const repo of repositories) {
    const key = repo.fullName.toLowerCase();
    if (!matches.has(key) && words.every((word) => key.includes(word))) matches.set(key, repo);
  }

  const ordered: Repository[] = [];
  for (const name of recents) {
    const key = name.toLowerCase();
    const repo = matches.get(key);
    if (repo) {
      ordered.push(repo);
      matches.delete(key);
    }
  }
  const remaining = [...matches].sort(([a], [b]) => a.localeCompare(b));
  return [...ordered, ...remaining.map(([, repo]) => repo)];
}
