import type { CloudRow } from "./cloud-sessions";

export function sessionSearchMatcher(query: string): ((title: string, detail: string | null) => boolean) | undefined {
  const text = query.trim().toLowerCase();
  if (!text) return;
  const words = text.split(/\s+/);
  return (title, detail) => {
    const label = `${title} ${detail ?? ""}`.toLowerCase();
    return words.every((word) => label.includes(word));
  };
}

export function searchCloudRows<T extends Pick<CloudRow, "title" | "project">>(rows: readonly T[], query: string): T[] {
  const matches = sessionSearchMatcher(query);
  return matches ? rows.filter((row) => matches(row.title, row.project)) : [];
}
