export interface DiffLine {
  kind: "add" | "remove" | "context";
  text: string;
}

export interface DiffHunk {
  header: string;
  lines: DiffLine[];
}

export interface DiffFile {
  path: string;
  added: number;
  removed: number;
  hunks: DiffHunk[];
  /** Git's file headers, useful for binary, mode-only and rename-only changes. */
  headers: string[];
}

const QUOTED = /^"(?:[^"\\]|\\.)*"/;
const ESCAPES: Record<string, string> = { a: "\x07", b: "\b", t: "\t", n: "\n", v: "\v", f: "\f", r: "\r" };

function unquote(path: string): string {
  if (!QUOTED.test(path)) return path;
  return path.slice(1, -1).replace(/(?:\\[0-7]{3})+|\\(.)/g, (escaped, char: string | undefined) => {
    if (char !== undefined) return ESCAPES[char] ?? char;
    const bytes = escaped.slice(1).split("\\").map((octal) => Number.parseInt(octal, 8));
    try {
      return decodeURIComponent(bytes.map((byte) => "%" + byte.toString(16).padStart(2, "0")).join(""));
    } catch {
      return String.fromCharCode(...bytes);
    }
  });
}

function markedPath(value: string): string | undefined {
  const path = unquote(value.split("\t", 1)[0] ?? "");
  return path && path !== "/dev/null" ? path.replace(/^[ab]\//, "") : undefined;
}

function gitHeaderPath(header: string): string {
  const quoted = QUOTED.exec(header)?.[0];
  if (quoted) return markedPath(quoted) ?? header;
  // Paths with spaces can be unquoted. Git repeats the path here for binary and mode-only edits.
  for (const split of header.matchAll(/ b\//g)) {
    if (header.slice(2, split.index) === header.slice(split.index + 3)) return header.slice(split.index + 3);
  }
  return header.replace(/^a\//, "");
}

/** Parses the Git unified diff returned by the workbench. Line text keeps its diff prefix. */
export function parseUnifiedDiff(patch: string): DiffFile[] {
  const files: DiffFile[] = [];
  const lines = patch.split("\n");
  if (lines.at(-1) === "") lines.pop();
  let file: DiffFile | undefined;
  let hunk: DiffHunk | undefined;
  for (const raw of lines) {
    const line = raw.replace(/\r$/, "");
    if (line.startsWith("diff --git ")) {
      file = { path: gitHeaderPath(line.slice(11)), added: 0, removed: 0, hunks: [], headers: [] };
      files.push(file);
      hunk = undefined;
    } else if (!file) {
      continue;
    } else if (line.startsWith("@@ ")) {
      hunk = { header: line, lines: [] };
      file.hunks.push(hunk);
    } else if (hunk) {
      const kind = line.startsWith("+") ? "add" : line.startsWith("-") ? "remove" : "context";
      if (kind === "add") file.added++;
      if (kind === "remove") file.removed++;
      hunk.lines.push({ kind, text: line });
    } else {
      file.headers.push(line);
      if (line.startsWith("+++ ") || line.startsWith("--- ")) file.path = markedPath(line.slice(4)) ?? file.path;
      if (line.startsWith("rename to ")) file.path = unquote(line.slice(10));
    }
  }
  return files;
}
