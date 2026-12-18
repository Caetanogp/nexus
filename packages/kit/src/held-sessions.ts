/**
 * The notice that Gateway holds the organization's Remote control sessions (`GET /v1/orgs/session-encryption`).
 *
 * Gateway answers `endToEnd`, the stored choice, and `notice`, what to tell the person. An older Gateway sends no
 * `notice`: the app then shows nothing. Every member reads it. Owners and admins answer it with
 * `PUT /v1/orgs/session-encryption`: `endToEnd: true` keeps end-to-end encryption, `false` lets Gateway hold the
 * sessions now.
 *
 * While `notice.waiting` is true the session server refuses the organization (409 `end_to_end_org`). The apps then
 * stay on the sealed path (`session-server.ts`), and show no error for it.
 */
import type { Role } from "./api";

/** What Gateway tells the person about held sessions. `heldFrom` is Unix ms, or null when the date is not set yet. */
export type SessionHoldNotice = { personal: boolean; heldFrom: number | null; waiting: boolean; adminChose: boolean };

/** The organization's session encryption. `notice` is absent on an older Gateway. */
export type SessionEncryption = { endToEnd: boolean | null; notice?: SessionHoldNotice };

/** The privacy policy that the personal notice links to. */
export const PRIVACY_POLICY_URL = "https://github.com/nexus-xyz/nexus/blob/main/PRIVACY.md";

export const PERSONAL_HELD_TEXT = "Nexus servers store your remote control sessions, encrypted at rest. Organizations that keep end-to-end encryption are not affected.";
export const PRIVACY_LINK_TEXT = "Read more in our privacy policy.";
export const KEEP_END_TO_END = "Keep end-to-end encryption";
export const START_NOW = "Start now";

const COMPANY_REST = "This lets you read and steer sessions from any device, even when the computer is asleep. Organizations that keep end-to-end encryption are not affected: Nexus servers store none of their sessions.";

/**
 * The notice to show.
 * - `decide`: an owner or admin of a company organization, with Keep end-to-end encryption and Start now.
 * - `inform`: any other member of a company organization. No buttons.
 * - `personal`: a personal account, with a link to the privacy policy.
 *
 * `key` names what the person dismissed. A new date makes a new key, so the notice shows again.
 */
export type HeldSessionNotice =
  | { kind: "decide" | "inform"; key: string; text: string }
  | { kind: "personal"; key: string; text: string; link: string };

/** Gateway's answer, or undefined when it is not one. A `notice` that is not complete counts as absent. */
export function readSessionEncryption(body: unknown): SessionEncryption | undefined {
  if (!body || typeof body !== "object") return undefined;
  const raw = body as Record<string, unknown>;
  const endToEnd = typeof raw.endToEnd === "boolean" ? raw.endToEnd : null;
  const notice = raw.notice;
  if (!notice || typeof notice !== "object") return { endToEnd };
  const fields = notice as Record<string, unknown>;
  if (typeof fields.personal !== "boolean") return { endToEnd };
  const heldFrom = typeof fields.heldFrom === "number" && Number.isFinite(fields.heldFrom) ? fields.heldFrom : null;
  return { endToEnd, notice: { personal: fields.personal, heldFrom, waiting: fields.waiting === true, adminChose: fields.adminChose === true } };
}

/** An owner or an admin: the people who answer the notice. */
export function answersHeldNotice(role: Role | string | undefined): boolean {
  return role === "owner" || role === "admin";
}

/** `heldFrom` as a local date, such as "18 December 2026". */
export function heldDate(at: number): string {
  return new Date(at).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });
}

/** The company notice's text: from the date, or "Soon" when Gateway has not set one. */
export function companyHeldText(heldFrom: number | null, date: (at: number) => string = heldDate): string {
  const start = heldFrom === null ? "Soon" : `From ${date(heldFrom)},`;
  return `${start} Nexus servers will store your organization's remote control sessions, encrypted at rest. ${COMPANY_REST}`;
}

/**
 * The notice for this person, or null. Nothing when Gateway sent no notice, or when an admin chose to keep end-to-end
 * encryption. An owner or admin who already chose sees nothing either.
 */
export function heldSessionNotice(state: SessionEncryption | undefined, admin: boolean, date: (at: number) => string = heldDate): HeldSessionNotice | null {
  const notice = state?.notice;
  if (!notice) return null;
  if (notice.adminChose && state.endToEnd === true) return null;
  if (notice.personal) return { kind: "personal", key: "personal", text: PERSONAL_HELD_TEXT, link: PRIVACY_POLICY_URL };
  if (admin && notice.adminChose) return null;
  return { kind: admin ? "decide" : "inform", key: `company:${notice.heldFrom ?? "soon"}`, text: companyHeldText(notice.heldFrom, date) };
}
