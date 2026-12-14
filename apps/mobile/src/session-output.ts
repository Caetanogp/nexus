/**
 * What a coding session produced, read from its timeline for the phone's Summary (DESIGN.md "Sessions on the phone",
 * Summary): what changed in plain words, the running preview, the screenshots the agent took, and its pull request.
 *
 * The session's events are the only source today. No event kind carries a summary, a preview, a screenshot list or a
 * pull request, so each is read from what the agent did:
 * - what changed: the agent's last answer in the latest turn that edited files, cut to four sentences;
 * - the preview: the latest dev server address a command printed or the agent wrote (`localhost:5173`), found by the
 *   desktop's own rules;
 * - screenshots: images that came back from a screenshot, browser or computer-use tool, or from reading an image the
 *   agent saved under `.nexus/artifacts/`;
 * - the pull request: what `gh pr …` commands and GitHub tools printed, as the agent last saw it;
 * - what was too large: screenshots a cloud machine left out of its history, and events it sent without a body.
 *
 * Pure: no React Native, so vitest runs it.
 */
import type { SessionEvent } from "@nexus/kit";
import type { OpenedEvent } from "@nexus/kit/synced-sessions";
import type { InlineImage } from "@nexus/kit/synced-timeline";
import { spokenAgo } from "./ago";
import { isFileEdit } from "./turn-output";

export interface OutputSummary {
  /** Two to four plain sentences. */
  text: string;
  /** When the turn that wrote it ended, in milliseconds; null when the events carry no time. */
  at: number | null;
}

/**
 * A dev server the agent started. Its address is on the machine that runs the agent, so the phone opens it only through
 * a forwarded link: a cloud machine's port link (`POST /v1/cloud/machines/{id}/links`). A computer has none yet.
 */
export interface Preview {
  /** As the agent saw it: `http://localhost:5173/settings`. */
  url: string;
  /** The port to forward. */
  port: number;
  /** As the card shows it: `localhost:5173/settings`. */
  label: string;
}

export interface Screenshot {
  id: string;
  /** A data URL, ready for `<Image source={{ uri }}>`. */
  uri: string;
  caption: string;
  at: number | null;
}

export type PullState = "draft" | "open" | "merged" | "closed";
export type PullChecks = { state: "passing" } | { state: "failing"; failed: number } | { state: "running" };

export interface PullRequest {
  url: string;
  /** `owner/name`. */
  repo: string;
  number: number;
  title: string | null;
  /** Null when the agent only named the pull request and never read its state. */
  state: PullState | null;
  /** The checks as the agent last read them; null when it never did. */
  checks: PullChecks | null;
}

export interface SessionOutput {
  summary: OutputSummary | null;
  preview: Preview | null;
  /** Newest first. */
  screenshots: Screenshot[];
  pr: PullRequest | null;
  /** How many files the agent edited. */
  changedFiles: number;
  /** What the history left out as too large: screenshots the machine could not shrink, and whole events. */
  tooLarge: TooLarge;
}

export interface TooLarge {
  screenshots: number;
  events: number;
}

/**
 * What a cloud session's history left out (`cloudEventsToOpened`): how many events came without a body, and how many
 * images each tool result lost, by its call's id. A cloud machine draws an event's images smaller to fit Gateway's
 * per-event cap, and counts in `imagesOmitted` those that still did not fit (`crates/nexus-host/src/cloud_history/shrink.rs`).
 */
export interface LeftOut {
  events: number;
  images: ReadonlyMap<string, number>;
}

const NOTHING_LEFT_OUT: LeftOut = { events: 0, images: new Map() };

/** What `history` (a cloud session's `cloudEventsToOpened`) left out. */
export function leftOut(history: { opened: readonly OpenedEvent[]; omitted: number }): LeftOut {
  const images = new Map<string, number>();
  for (const entry of history.opened) {
    if (entry.state !== "open" || entry.event.kind !== "toolResult") continue;
    const { id, imagesOmitted } = entry.event;
    if (typeof id === "string" && typeof imagesOmitted === "number" && imagesOmitted > 0) images.set(id, (images.get(id) ?? 0) + imagesOmitted);
  }
  return { events: history.omitted, images };
}

/** At most this many screenshots, the newest. */
export const MAX_SCREENSHOTS = 24;
const MAX_SENTENCES = 4;
const MAX_SUMMARY_CHARS = 480;

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw => (value && typeof value === "object" && !Array.isArray(value) ? (value as Raw) : {});
const str = (value: unknown): string => (typeof value === "string" ? value : "");

interface Call {
  name: string;
  input: Raw;
  /** A sub-agent made it. */
  nested: boolean;
  denied: boolean;
}

/** What `timeline` (a synced or cloud session's `syncedTimeline`) produced. `left` is what its history left out. */
export function sessionOutput(timeline: { events: readonly SessionEvent[]; images: readonly InlineImage[] }, left: LeftOut = NOTHING_LEFT_OUT): SessionOutput {
  const images = new Map(timeline.images.map((image) => [image.id, image]));
  let shotsLeftOut = 0;
  const calls = new Map<string, Call>();
  const approvals = new Map<string, string>();
  const files = new Set<string>();
  const pulls = new PullRequests();
  const screenshots: Screenshot[] = [];
  const seen = new Set<string>();
  let preview: Preview | null = null;
  let summary: OutputSummary | null = null;
  // The turn being read: whether it edited a file, and its latest answer.
  let edited = false;
  let answer: { text: string; at: number | null } | null = null;
  const endTurn = (at: number | null) => {
    if (edited && answer) {
      const text = plainSummary(answer.text);
      if (text) summary = { text, at: at ?? answer.at };
    }
    edited = false;
    answer = null;
  };

  for (const event of timeline.events) {
    const at = event.at ?? null;
    switch (event.kind) {
      case "user":
      case "turnStart":
        endTurn(null);
        break;
      case "turnEnd":
        endTurn(at);
        break;
      case "text":
        if (event.parent) break;
        answer = { text: event.text, at };
        preview = serverIn(event.text) ?? preview;
        pulls.mention(event.text);
        break;
      case "tool":
        calls.set(event.id, { name: event.name, input: record(event.input), nested: !!event.parent, denied: false });
        break;
      case "approval":
        if (event.toolUseId) approvals.set(event.requestId, event.toolUseId);
        break;
      case "approvalResolved": {
        const call = calls.get(approvals.get(event.requestId) ?? "");
        if (call && (event.decision === "deny" || event.decision === "expired")) call.denied = true;
        break;
      }
      case "toolResult": {
        const call = calls.get(event.id);
        if (!call || call.denied) break;
        if (isFileEdit(call.name) && !event.isError && !call.nested) {
          const path = str(call.input.file_path) || str(call.input.notebook_path) || str(call.input.path);
          if (path) files.add(path);
          edited = true;
        }
        if (!event.isError) preview = commandServer(call, event.output) ?? preview;
        pulls.read(call, event.output, event.isError ?? false);
        if (event.isError || !isScreenshot(call)) break;
        shotsLeftOut += left.images.get(event.id) ?? 0;
        if (!event.images?.length) break;
        for (const id of event.images) {
          const image = images.get(id);
          const key = image && `${image.data.length}:${image.data.slice(0, 96)}:${image.data.slice(-96)}`;
          if (!image || !key || seen.has(key)) continue;
          seen.add(key);
          screenshots.push({ id, uri: `data:${image.mediaType};base64,${image.data}`, caption: captionOf(call, image), at });
        }
        break;
      }
      default:
        break;
    }
  }
  endTurn(null);
  return {
    summary,
    preview,
    screenshots: screenshots.reverse().slice(0, MAX_SCREENSHOTS),
    pr: pulls.latest(),
    changedFiles: files.size,
    tooLarge: { screenshots: shotsLeftOut, events: left.events },
  };
}

/** Whether there is anything for the Summary to show. Events left out alone are not: the Transcript says so. */
export function hasOutput(output: SessionOutput): boolean {
  return !!(output.summary || output.preview || output.screenshots.length || output.tooLarge.screenshots || output.pr || output.changedFiles);
}

/** At most this many earlier history pages read for the Summary (`needsEarlier`), past the latest. */
export const SUMMARY_EARLIER_PAGES = 5;

/**
 * Whether the Summary reads earlier history: the loaded events hold no pull request or no turn that edited files. A
 * long session's latest page may hold neither.
 */
export function needsEarlier(output: SessionOutput): boolean {
  return !output.pr || !output.summary;
}

/**
 * Whether the Summary shows: the session finished or paused, not while the agent works. `running` is the session's own
 * state (a synced thread's `running` status; a cloud session `running` or `starting` on an awake machine). A running
 * session whose latest turn has ended waits for the person, so it shows too.
 */
export function outputShown(running: boolean, events: readonly SessionEvent[]): boolean {
  if (!running) return true;
  const started = events.findLastIndex((event) => event.kind === "turnStart" || event.kind === "user");
  const ended = events.findLastIndex((event) => event.kind === "turnEnd");
  return ended >= 0 && ended > started;
}

export type SessionTab = "summary" | "transcript";

/**
 * Which half of a session's screen shows (DESIGN.md, A session): with output at rest, Summary and Transcript under one
 * control, on Summary unless the person picked Transcript; otherwise no control, the transcript alone (null).
 */
export function sessionTab(summaryShown: boolean, picked: SessionTab | null): SessionTab | null {
  return summaryShown ? picked ?? "summary" : null;
}

// The preview.

// The desktop's rules for opening a preview on its own (`apps/desktop/src/side/browser/auto_preview.rs`), so both
// find the same address: the output of a command that starts a server, or that says a server is ready, and the
// agent's own words when they say so. A file read is never a server.

const ANSI = /\x1b\[[0-9;?]*[A-Za-z]/g;
const COMMAND_TOOLS = new Set(["Bash", "BashOutput", "KillShell", "KillBash"]);
const SERVER_COMMAND =
  /\b(?:(?:npm|pnpm|yarn|bun)\s+(?:run\s+)?(?:dev|start|serve|preview)|(?:next|astro|nuxt)\s+(?:dev|start)|(?:http-server|uvicorn)|python3?\s+-m\s+(?:http\.server|uvicorn)|flask\s+run|rails\s+(?:server|s))\b|\bvite(?:\s+(?:dev|serve|preview)\b|\s*(?:--|$))/;
const READY_OUTPUT = /\b(?:local\s*:|(?:now\s+)?listening\s+(?:at|on)|server\s+ready|ready\s+(?:at|on)|running\s+(?:at|on)|(?:live|available)\s+at|preview(?:\s+is)?\s+(?:at|on))[^\n]*https?:\/\//i;
const CONTENT_COMMAND = /^\s*(?:cat|head|tail|sed|rg|grep|find|ls|less|more)\b/;
const LOCAL = /\bhttps?:\/\/(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::(\d{1,5}))?(?:[/?#][^\s"'`<>()[\]{}]*)?/gi;

/** A server the command's output names: the last local address, when the command or its output says it is a server. */
function commandServer(call: Call, output: string): Preview | null {
  if (!COMMAND_TOOLS.has(call.name)) return null;
  const command = str(call.input.command);
  if (CONTENT_COMMAND.test(command)) return null;
  const clean = output.replace(ANSI, "");
  return SERVER_COMMAND.test(command) || READY_OUTPUT.test(clean) ? lastLocal(clean) : null;
}

/** A server the agent says is ready ("It's running at http://localhost:3000"), or null. */
export function serverIn(text: string): Preview | null {
  const clean = text.replace(ANSI, "");
  return READY_OUTPUT.test(clean) ? lastLocal(clean) : null;
}

function lastLocal(text: string): Preview | null {
  const match = [...text.matchAll(LOCAL)].at(-1);
  if (!match) return null;
  const url = match[0].replace(/[.,;:]+$/, "").replace(/\/\/(?:0\.0\.0\.0|127\.0\.0\.1|\[::1?\])/i, "//localhost");
  const port = match[1] ? Number(match[1]) : url.startsWith("https") ? 443 : 80;
  return { url, port, label: labelOf(url) };
}

/**
 * The preview's page through a forwarded port's link: the link's origin, with the path and query the agent opened.
 * The link may carry its own query (a token), which stays first.
 */
export function forwardedUrl(link: string, preview: Preview): string {
  const page = /^https?:\/\/[^/?#]+([^?#]*)(?:\?([^#]*))?(#.*)?$/i.exec(preview.url);
  const path = page?.[1] ?? "";
  const query = page?.[2] ?? "";
  if ((!path || path === "/") && !query && !page?.[3]) return link;
  const held = /^([^?#]*)(?:\?([^#]*))?/.exec(link)!;
  const joined = [held[2], query].filter(Boolean).join("&");
  return `${held[1]!.replace(/\/$/, "")}${path || "/"}${joined ? `?${joined}` : ""}${page?.[3] ?? ""}`;
}

function labelOf(url: string): string {
  return url.replace(/^https?:\/\//i, "").replace(/\/$/, "");
}

// Screenshots.

const SHOOTS = /screenshot|screen_shot|snapshot|computer|browser|playwright|puppeteer|chrome|simulator|capture/i;
const SAVED_SHOT = /\.nexus\/artifacts\/|screen[-_ ]?shot|capture|snapshot/i;

/** A call whose images are what the agent looked at on a screen, not an image file it read from the repository. */
function isScreenshot(call: Call): boolean {
  if (SHOOTS.test(call.name)) return true;
  const path = str(call.input.file_path) || str(call.input.path);
  return !!path && SAVED_SHOT.test(path);
}

function captionOf(call: Call, image: InlineImage): string {
  for (const key of ["caption", "description", "title", "name", "filename"]) {
    const value = str(call.input[key]).trim();
    if (value) return firstLine(value);
  }
  const url = str(call.input.url);
  if (url) return labelOf(url);
  const path = str(call.input.file_path) || str(call.input.path);
  if (path) return path.split(/[/\\]/).pop()!.replace(/\.[a-z0-9]+$/i, "").replace(/[-_]+/g, " ");
  return image.name?.trim() || "Screenshot";
}

// What changed.

const FILLER = /^(?:done|all done|perfect|great|excellent|awesome|ok(?:ay)?|sure|got it|finished)[.!]*$/i;

/** An answer as up to four plain sentences: no code, headings, list marks, emphasis or link targets. */
export function plainSummary(answer: string): string {
  const lines = answer
    .replace(/```[\s\S]*?(?:```|$)/g, "\n")
    .split("\n")
    // A heading names a part of the answer; it is not a sentence.
    .filter((line) => !/^\s{0,3}#{1,6}\s/.test(line))
    .map((line) =>
      line
        .replace(/^\s*(?:[-*+]|\d+[.)])\s+/, "")
        .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
        .replace(/(\*\*|__|\*|_|`)(.+?)\1/g, "$2")
        .replace(/\s+/g, " ")
        .trim(),
    )
    // A line that only leads into a list ("Here's what I changed:") says nothing on its own.
    .filter((line) => line && !line.endsWith(":") && !/^\|/.test(line));
  const sentences: string[] = [];
  for (const line of lines) {
    const ended = /[.!?]["”')]?$/.test(line) ? line : `${line}.`;
    for (const sentence of ended.match(/[^.!?]+(?:[.!?]+["”')]?|$)/g) ?? []) {
      const trimmed = sentence.trim();
      if (trimmed && !FILLER.test(trimmed)) sentences.push(trimmed);
    }
    if (sentences.length >= MAX_SENTENCES) break;
  }
  const text = sentences.slice(0, MAX_SENTENCES).join(" ");
  return text.length > MAX_SUMMARY_CHARS ? `${text.slice(0, MAX_SUMMARY_CHARS - 1).trimEnd()}…` : text;
}

function firstLine(value: string, max = 80): string {
  const line = value.trim().split("\n")[0] ?? "";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

// The pull request.

const PULL = /https:\/\/github\.com\/([\w.-]+)\/([\w.-]+)\/pull\/(\d+)/g;
const PULL_START = new RegExp(`^${PULL.source}`);
const ALONE = new RegExp(`^${PULL.source}/?$`);
const GH_PR = /\bgh\s+pr\s+(create|view|edit|merge|ready|close|reopen|checks)\b/;
const GITHUB_TOOL = /github|pull|connector/i;

export function pullRequestFromUrl(url: string, title: string | null = null): PullRequest | null {
  const match = ALONE.exec(url);
  if (!match) return null;
  const [, owner, repo, number] = match;
  return { url: match[0].replace(/\/$/, ""), repo: `${owner}/${repo}`, number: Number(number), title, state: null, checks: null };
}

/** The pull requests the agent touched, by URL, and which it touched last. */
class PullRequests {
  private byUrl = new Map<string, PullRequest>();
  private last: string | null = null;

  latest(): PullRequest | null {
    return this.last ? this.byUrl.get(this.last) ?? null : null;
  }

  /** The agent named a pull request in its answer: known, but its state is not. */
  mention(text: string) {
    for (const match of text.matchAll(PULL)) this.touch(match[0], {});
  }

  read(call: Call, output: string, isError: boolean) {
    const command = call.name === "Bash" ? str(call.input.command) : "";
    const gh = GH_PR.exec(command)?.[1];
    if (gh) return this.gh(gh, command, output, isError);
    if (!GITHUB_TOOL.test(call.name) || isError || call.name === "WebFetch") return;
    const json = parseJson(output);
    if (json) for (const pull of pullObjects(json)) this.touch(pull.url, pull.facts);
  }

  private gh(sub: string, command: string, output: string, isError: boolean) {
    const named = PULL.exec(command)?.[0] ?? null;
    PULL.lastIndex = 0;
    const number = /\bgh\s+pr\s+\w+\s+#?(\d+)\b/.exec(command)?.[1];
    const target = named ?? (number ? this.byNumber(Number(number)) : this.last);
    switch (sub) {
      case "create": {
        // As the desktop links a created pull request (`crates/nexus-workbench/src/created_pulls.rs`): a URL alone on
        // its line, from a script that does not also list or look up others.
        if (/\bgh\s+(?:pr\s+(?:list|status)|api)\b/.test(command)) return;
        const url = output.split("\n").map((line) => line.trim()).filter((line) => ALONE.test(line)).at(-1);
        if (!url || (isError && !/already exists/i.test(output))) return;
        const title = /(?:--title|-t)(?:\s+|=)(?:"((?:[^"\\]|\\.)*)"|'([^']*)')/.exec(command);
        this.touch(url, { title: title ? (title[1] ?? title[2])!.replace(/\\(.)/g, "$1") : undefined, state: isError ? undefined : /\s(?:--draft|-d)\b/.test(command) ? "draft" : "open" });
        return;
      }
      case "view": {
        if (isError) return;
        const json = parseJson(output);
        const pull = json ? pullObjects(json)[0] : viewText(output);
        if (pull) this.touch(pull.url, pull.facts);
        return;
      }
      case "checks": {
        const checks = checksText(output);
        if (target && checks) this.touch(target, { checks });
        return;
      }
      default: {
        if (isError || !target || (sub === "merge" && /\s--auto\b/.test(command))) return;
        const state: PullState | undefined = sub === "merge" ? "merged" : sub === "close" ? "closed" : sub === "ready" || sub === "reopen" ? "open" : undefined;
        this.touch(target, state ? { state } : {});
      }
    }
  }

  private byNumber(number: number): string | null {
    for (const pull of this.byUrl.values()) if (pull.number === number) return pull.url;
    return null;
  }

  private touch(url: string, facts: Partial<Pick<PullRequest, "title" | "state" | "checks">>) {
    const match = PULL_START.exec(url)?.[0];
    const pull = match && pullRequestFromUrl(match);
    if (!pull) return;
    const key = pull.url;
    const held = this.byUrl.get(key) ?? pull;
    this.byUrl.set(key, {
      ...held,
      title: facts.title?.trim() || held.title,
      state: facts.state ?? held.state,
      checks: facts.checks ?? held.checks,
    });
    this.last = key;
  }
}

type Found = { url: string; facts: Partial<Pick<PullRequest, "title" | "state" | "checks">> };

function parseJson(output: string): unknown {
  const trimmed = output.trim();
  if (!/^[[{]/.test(trimmed)) return undefined;
  try {
    return JSON.parse(trimmed);
  } catch {
    return undefined;
  }
}

/** Pull requests in JSON: `gh pr view --json …`, or GitHub's REST shape that MCP and connector tools return. */
function pullObjects(json: unknown, depth = 0): Found[] {
  if (depth > 3) return [];
  if (Array.isArray(json)) return json.length === 1 ? pullObjects(json[0], depth + 1) : [];
  const object = record(json);
  const url = [object.html_url, object.url].map(str).find((value) => /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/.test(value));
  if (!url) return Object.values(object).flatMap((value) => (value && typeof value === "object" ? pullObjects(value, depth + 1) : []));
  const state = str(object.state).toLowerCase();
  const merged = object.merged === true || !!str(object.merged_at) || !!str(object.mergedAt) || state === "merged";
  const draft = object.draft === true || object.isDraft === true;
  return [{
    url,
    facts: {
      title: str(object.title) || undefined,
      state: merged ? "merged" : state === "closed" ? "closed" : state === "open" ? (draft ? "draft" : "open") : undefined,
      checks: Array.isArray(object.statusCheckRollup) ? checksRollup(object.statusCheckRollup) ?? undefined : undefined,
    },
  }];
}

/** `gh pr view` without `--json`, as it prints to a pipe: `title:\t…`, `state:\tOPEN`, `url:\t…`. */
function viewText(output: string): Found | null {
  const field = (name: string) => new RegExp(`^${name}:\\t(.*)$`, "m").exec(output)?.[1]?.trim() ?? "";
  const url = field("url");
  if (!/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/.test(url)) return null;
  const state = field("state").toLowerCase();
  return {
    url,
    facts: {
      title: field("title") || undefined,
      state: state === "draft" || state === "open" || state === "merged" || state === "closed" ? state : undefined,
    },
  };
}

const FAILED = new Set(["failure", "timed_out", "cancelled", "action_required", "error", "startup_failure"]);
const WAITING = new Set(["pending", "queued", "in_progress", "waiting", "requested", "expected"]);

/** `statusCheckRollup` from `gh pr view --json`: check runs (`status`, `conclusion`) and status contexts (`state`). */
function checksRollup(rollup: unknown[]): PullChecks | null {
  let failed = 0;
  let waiting = 0;
  let total = 0;
  for (const raw of rollup) {
    const check = record(raw);
    const status = str(check.status).toLowerCase();
    const outcome = (str(check.conclusion) || str(check.state)).toLowerCase();
    total += 1;
    if (FAILED.has(outcome)) failed += 1;
    else if ((status && status !== "completed") || WAITING.has(outcome)) waiting += 1;
  }
  return verdict(total, failed, waiting);
}

/** `gh pr checks`, as it prints to a pipe: one check a line, `name\tpass|fail|pending|skipping\t…`. */
function checksText(output: string): PullChecks | null {
  let failed = 0;
  let waiting = 0;
  let total = 0;
  for (const line of output.split("\n")) {
    const outcome = line.split("\t")[1]?.trim().toLowerCase();
    if (!outcome) continue;
    total += 1;
    if (outcome === "fail" || outcome === "cancel") failed += 1;
    else if (outcome === "pending") waiting += 1;
  }
  return verdict(total, failed, waiting);
}

function verdict(total: number, failed: number, waiting: number): PullChecks | null {
  if (!total) return null;
  if (failed) return { state: "failing", failed };
  return waiting ? { state: "running" } : { state: "passing" };
}

// Words.

/** "Updated just now", "Updated 3 minutes ago", as VoiceOver would say the drawer's age. */
export function updatedWords(at: number, now = Date.now()): string {
  const spoken = spokenAgo(new Date(at).toISOString(), now);
  return spoken === "just now" ? "Updated just now" : /^\d/.test(spoken) ? `Updated ${spoken} ago` : `Updated ${spoken}`;
}

/** "Open", "Merged", …, as the pull request row says its state. */
export const PULL_STATE_WORDS: Record<PullState, string> = { draft: "Draft", open: "Open", merged: "Merged", closed: "Closed" };

/** "checks passing", "2 checks failing", "checks running". */
export function checksWords(checks: PullChecks): string {
  if (checks.state === "failing") return `${checks.failed} ${checks.failed === 1 ? "check" : "checks"} failing`;
  return checks.state === "passing" ? "checks passing" : "checks running";
}

/** "4 files changed · no pull request yet". */
export function noPullWords(changedFiles: number): string {
  return `${changedFileWords(changedFiles)} · no pull request yet`;
}

export function changedFileWords(count: number): string {
  return `${count} ${count === 1 ? "file" : "files"} changed`;
}

/** "2 screenshots were too large to show", "1 screenshot and 3 events were too large to show"; null when none were. */
export function tooLargeWords({ screenshots, events }: TooLarge): string | null {
  const parts = [
    screenshots ? `${screenshots} ${screenshots === 1 ? "screenshot" : "screenshots"}` : "",
    events ? `${events} ${events === 1 ? "event" : "events"}` : "",
  ].filter(Boolean);
  if (!parts.length) return null;
  return `${parts.join(" and ")} ${screenshots + events === 1 ? "was" : "were"} too large to show`;
}

/** What Ask to fix and Ask for a pull request put in the composer. Neither sends on its own. */
export const ASK_TO_FIX = "Fix the failing checks";
export const ASK_FOR_PULL = "Open a pull request for these changes";
