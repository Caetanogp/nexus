import { EMAIL_PENDING, invitationsClosed, invitationsCount, invitationsNotice, type ReferralList, type ReferredPerson, referralInvitations, referralReward, referralTermsFor, referredErased, rewardsGrantedText } from "@nexus/kit";

/**
 * Global and Account settings on the phone (brand v5's P96, P68): the words a key's row, the referral page and the
 * accounts list say. No React Native here, so the repository's vitest (`vitest.config.ts` at the root) runs it.
 */

const DAY = 86_400_000;
const date = (at: number, year: boolean) => new Date(at).toLocaleDateString("en-GB", { day: "numeric", month: "short", ...(year ? { year: "numeric" } : {}) });

/**
 * When a key stops working, said whole so a bare date is never read as when it was made: "Never expires", "Expires in 6
 * days" inside a month, "Expires 1 Feb 2027" past that, and "Expired 1 Oct" once it has.
 */
export function keyExpiry(expiresAt: string | undefined, now = Date.now()): string {
  if (!expiresAt) return "Never expires";
  const at = new Date(expiresAt).getTime();
  if (!Number.isFinite(at)) return "Never expires";
  const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear();
  if (at <= now) return `Expired ${date(at, !sameYear)}`;
  const days = Math.ceil((at - now) / DAY);
  if (days <= 1) return "Expires tomorrow";
  if (days <= 30) return `Expires in ${days} days`;
  return `Expires ${date(at, true)}`;
}

/** A key's second line: its start, so you know it in a list, then when it stops working: "nx_8f2k… · Expires in 6 days". */
export const keyLine = (prefix: string, expiresAt: string | undefined, now = Date.now()) => `${prefix}… · ${keyExpiry(expiresAt, now)}`;

/** A person as the keys list names them. */
export interface KeyOwner {
  userId: string;
  name?: string;
  email?: string;
}

/**
 * Everyone's keys (owners and admins), one group per person: yours first as "You", then the others by name. A key whose
 * person is not among `people` (they left, or the members list failed) is "Another member", never their raw id.
 */
export function keysByPerson<T extends { userId: string }>(keys: T[], people: KeyOwner[], me: string | undefined): { userId: string; title: string; mine: boolean; keys: T[] }[] {
  const groups = new Map<string, T[]>();
  for (const key of keys) groups.set(key.userId, [...(groups.get(key.userId) ?? []), key]);
  const title = (userId: string) => {
    const person = people.find((p) => p.userId === userId);
    return person?.name || person?.email || "Another member";
  };
  return [...groups]
    .map(([userId, keys]) => ({ userId, keys, mine: userId === me, title: userId === me ? "You" : title(userId) }))
    .sort((a, b) => (a.mine !== b.mine ? (a.mine ? -1 : 1) : a.title.localeCompare(b.title)));
}

/**
 * Whether a person's invite link is their handle (`/r/<handle>`) when the Gateway sends one. Off until the Gateway sends
 * `handle` only while handle links resolve on the web side (its referral-handle switch): with that switch off, a
 * `/r/<handle>` click credits nobody. Turn it on in the release that follows the switch going on.
 */
export const HANDLE_LINKS = false;

/** The link to share: `/r/<handle>`, or `/r/<code>` for a person with no handle, on Nexus UI (`referrals.ts`). It is also the link an invitation text carries. */
export const referralLink = (ui: string, code: string) => `${ui.replace(/\/+$/, "")}/r/${encodeURIComponent(code)}`;

/**
 * A referred person as the list shows them: the Gateway's masked email with the board's dots, Erased once they erased
 * their account, or Email pending for a live person Nexus has no email for yet.
 */
export const referredEmail = (person: Pick<ReferredPerson, "email" | "erased">) =>
  person.email ? person.email.replace(/\*+/g, "•••") : referredErased(person) ? "Erased" : EMAIL_PENDING;

/** "4 joined", or "50+ joined" while more pages are left: the Gateway gives no total. */
export const joinedLine = (loaded: number, more: boolean) => `${more ? `${loaded}+` : loaded} joined`;

/** The phone's reward words: no purchase condition and no link to the terms, which are on the web. */
export const phoneRewardBody = (reward: string) => `Get ${reward} of promotional credit when a person who joined through your link qualifies.`;

/** The invitation on iOS, with no reward: what the link does, and nothing it earns. */
export const INVITE_ONLY_OFFER = {
  title: "Invite people to Nexus",
  body: "Share your link. People who join through it show here.",
} as const;

/**
 * The offer and sharing follow program state, independently of invitation allowance. The reward's words and amount
 * come from the kit (`referralTerms`): no amount while Nexus pays none. While sign-up is invite-only, a link
 * that admits nobody is hidden and the kit's notice takes the title: `usedUp` when the person used every
 * invitation, which the screen draws in the danger tone. `invites` is the count and the meter's share, as Nexus UI's.
 *
 * `rewards: false` (iOS) leaves out every reward: no amount, no condition, no progress. The reward pays for a purchase
 * on the web, and App Review forbids pointing to one (3.1.1) or rewarding referrals in a way it can read as
 * manipulating them (5.6.3). The link, the invitations and who joined stay.
 */
export function referralOffer(
  list: Pick<ReferralList, "enabled" | "code" | "handle" | "rewardProgress" | "rewardsGranted" | "invitesLeft" | "invitesAllowed" | "rewardsActive" | "rewardUsdDecimal">,
  ui: string | null | undefined,
  rewards = true,
  handleLinks = HANDLE_LINKS,
): { title: string; body: string; progress?: string; link?: string; invites?: { text: string; left: string | null; share: number | null }; usedUp: boolean } {
  if (list.enabled === false) {
    return rewards
      ? { title: "Referrals are paused", body: "Your referral history is still available. Sharing links and new rewards are paused.", usedUp: false }
      : { title: "Invitations are paused", body: "The people who joined through your link still show here. Sharing your link is paused.", usedUp: false };
  }
  const invites = referralInvitations(list);
  const notice = invitationsNotice(invites);
  const count = invitationsCount(invites);
  if (!rewards) {
    return {
      ...(notice ?? INVITE_ONLY_OFFER),
      link: ui && !invitationsClosed(invites) ? referralLink(ui, list.code) : undefined,
      invites: count ? { text: count.text, left: count.left, share: count.share } : undefined,
      usedUp: invites.kind === "used_up",
    };
  }
  const progress = list.rewardProgress;
  // The kit's words, the limit's at the limit, as Nexus UI and the desktop app say them.
  const reward = referralReward(list);
  const terms = referralTermsFor(reward, progress);
  // The kit's reward condition is a purchase on the web, which the phone may not point to (App Review 3.1.1): it says
  // only that the person qualifies. The kit's words stay for Nexus UI.
  const paying = reward !== null && (!progress || progress.granted < progress.limit);
  const body = paying ? phoneRewardBody(reward) : terms.body;
  const offer = notice ?? { title: terms.title, body };
  return {
    ...offer,
    // A staff account has no limit: only its count.
    progress: progress ? `${progress.granted} of ${progress.limit} lifetime rewards` : list.rewardsGranted !== undefined ? rewardsGrantedText(list.rewardsGranted) : "Reward progress unavailable on this Gateway",
    link: ui && !invitationsClosed(invites) ? referralLink(ui, (handleLinks && list.handle) || list.code) : undefined,
    invites: count ? { text: count.text, left: count.left, share: count.share } : undefined,
    usedUp: invites.kind === "used_up",
  };
}
