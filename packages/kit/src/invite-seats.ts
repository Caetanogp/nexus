/**
 * The seats invitations need, in an organization whose seats have a limit (the phone's Invite sheet). The dry run says
 * how many more seats the invitations need. Someone who may buy them confirms, and the send buys them (`addSeats`);
 * anyone else is told who can add seats. A real send that finds no free seat answers 409 `no_free_seat` with the same
 * numbers. The words match the desktop and the CLI (`nexus_client::invite_seats`).
 */
import type { InvitationsResponse, InviteSeats } from "./api";

export const NO_FREE_SEAT = "no_free_seat";
export const SEATS_NEED_BILLING = "seats_need_billing";
export const PAYMENT_FAILED = "payment_failed";
/** The permission in `GET /v1/tenants/me` that lets a caller buy seats. */
export const BILLING_PERMISSION = "org.billing";

export const ASK_OWNER = "No seat is free. Ask an owner to add seats.";
export const CONTACT_US = "Your plan's seats are all in use. Contact us to add seats.";
/** An owner or billing manager whose paid plan cannot add seats now (`canBuy: false`). */
export const CHECK_BILLING = "Your plan can't add seats right now. Check Billing.";
export const JOIN_FULL = "This organization has no free seat. Ask its owner to add one.";
/** The card was declined for the seats (Billing's words). */
export const CARD_DECLINED = "The card was declined. Nothing changed.";

export type SeatStep = { kind: "send" } | { kind: "buy"; seats: InviteSeats } | { kind: "blocked"; text: string };

/** Why the caller cannot add seats: seats that Nexus sets mean contact Nexus; an owner or billing manager checks Billing; anyone else asks an owner. */
export function blockedText(canBill: boolean, grant: boolean): string {
  if (grant) return CONTACT_US;
  return canBill ? CHECK_BILLING : ASK_OWNER;
}

/** The step before a real send. `canBill`: the caller holds `org.billing`. `grant`: Nexus sets the seats. */
export function seatStep(seats: InviteSeats | undefined, canBill: boolean, grant: boolean): SeatStep {
  if (!seats || seats.needed <= 0) return { kind: "send" };
  if (canBill && seats.canBuy) return { kind: "buy", seats };
  return { kind: "blocked", text: blockedText(canBill, grant) };
}

/** The numbers of a 409 `no_free_seat` (`error.nexus`); undefined for any other error. */
export function seatShortfall(error: unknown): InviteSeats | undefined {
  const e = error as { status?: number; code?: string; details?: Record<string, unknown> } | null;
  if (!e || e.status !== 409 || e.code !== NO_FREE_SEAT) return undefined;
  const d = e.details ?? {};
  const num = (key: string) => (typeof d[key] === "number" ? (d[key] as number) : 0);
  return { free: num("free"), pending: num("pending"), available: num("available"), needed: Math.max(1, num("needed")), canBuy: d.canBuy === true };
}

const seatWord = (count: number) => (count === 1 ? "seat" : "seats");

export function buyTitle(needed: number): string {
  return needed === 1 ? "Add a seat to invite" : `Add ${needed} seats to invite`;
}

export function buyAction(needed: number): string {
  return needed === 1 ? "Add seat and invite" : `Add ${needed} seats and invite`;
}

/** Who the invitations go to: the one email, else "3 people". */
export function inviteeText(emails: string[]): string {
  return emails.length === 1 ? emails[0]! : `${emails.length} people`;
}

/** The emails a dry run would invite. */
export function wouldInvite(answer: Pick<InvitationsResponse, "results">): string[] {
  return answer.results.filter((r) => r.status === "would_invite").map((r) => r.email);
}

/** What is due today, when it is more than nothing: "$3.21". */
export function seatsDue(seats: InviteSeats): string | undefined {
  const amount = Number(seats.amountDueUsd);
  return seats.amountDueUsd !== undefined && amount > 0 ? `$${amount.toFixed(2)}` : undefined;
}

function price(amount: string): string {
  const value = Number(amount);
  if (!Number.isFinite(value)) return `$${amount}`;
  return Number.isInteger(value) ? `$${value}` : `$${value.toFixed(2)}`;
}

/** "Inviting ana@acme.com needs 1 more seat. Each seat is $5 a month. You pay $3.21 today, prorated." */
export function buyBody(who: string, seats: InviteSeats): string {
  const needed = Math.max(1, seats.needed);
  let text = `Inviting ${who} needs ${needed} more ${seatWord(needed)}.`;
  if (seats.perSeatUsd !== undefined && seats.interval) text += ` Each seat is ${price(seats.perSeatUsd)} a ${seats.interval}.`;
  const due = seatsDue(seats);
  text += due ? ` You pay ${due} today, prorated.` : " You pay a prorated amount today.";
  return text;
}

/** "Invitation sent", with the seats a send bought. */
export function seatsAddedText(added: number | undefined): string | undefined {
  return added && added > 0 ? `Added ${added} ${seatWord(added)}` : undefined;
}
