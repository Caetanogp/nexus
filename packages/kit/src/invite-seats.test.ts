import { describe, expect, it } from "vitest";
import type { InviteSeats } from "./api";
import { CoreError } from "./core-client";
import {
  ASK_OWNER,
  CHECK_BILLING,
  CONTACT_US,
  buyAction,
  buyBody,
  buyTitle,
  inviteeText,
  seatShortfall,
  seatStep,
  seatsAddedText,
  wouldInvite,
} from "./invite-seats";

const need: InviteSeats = { limit: 5, free: 1, pending: 1, available: 0, needed: 2, canBuy: true, perSeatUsd: "5.00", amountDueUsd: "6.42", interval: "month" };

describe("seats an invitation needs", () => {
  it("offers the seats to whoever may buy them and tells anyone else who can", () => {
    expect(seatStep(need, true, false)).toEqual({ kind: "buy", seats: need });
    expect(seatStep(need, false, false)).toEqual({ kind: "blocked", text: ASK_OWNER });
    expect(seatStep(need, false, true)).toEqual({ kind: "blocked", text: CONTACT_US });
    expect(seatStep({ ...need, canBuy: false }, true, true)).toEqual({ kind: "blocked", text: CONTACT_US });
    expect(seatStep({ ...need, canBuy: false }, true, false)).toEqual({ kind: "blocked", text: CHECK_BILLING });
    expect(seatStep({ ...need, canBuy: false }, false, false)).toEqual({ kind: "blocked", text: ASK_OWNER });
    expect(seatStep({ ...need, needed: 0 }, false, false)).toEqual({ kind: "send" });
    expect(seatStep(undefined, false, false)).toEqual({ kind: "send" });
  });

  it("words the dialog from the API's numbers", () => {
    expect(buyTitle(1)).toBe("Add a seat to invite");
    expect(buyTitle(2)).toBe("Add 2 seats to invite");
    expect(buyAction(1)).toBe("Add seat and invite");
    expect(buyAction(2)).toBe("Add 2 seats and invite");
    expect(inviteeText(["ana@acme.com"])).toBe("ana@acme.com");
    expect(inviteeText(["a@x.co", "b@x.co"])).toBe("2 people");
    expect(buyBody("2 people", need)).toBe("Inviting 2 people needs 2 more seats. Each seat is $5 a month. You pay $6.42 today, prorated.");
    expect(buyBody("ana@acme.com", { ...need, needed: 1, perSeatUsd: "4.5", amountDueUsd: "3.2", interval: "year" })).toBe(
      "Inviting ana@acme.com needs 1 more seat. Each seat is $4.50 a year. You pay $3.20 today, prorated.",
    );
    expect(buyBody("ana@acme.com", { free: 0, pending: 0, available: 0, needed: 1, canBuy: true })).toBe(
      "Inviting ana@acme.com needs 1 more seat. You pay a prorated amount today.",
    );
    expect(seatsAddedText(1)).toBe("Added 1 seat");
    expect(seatsAddedText(0)).toBeUndefined();
    expect(
      wouldInvite({
        results: [
          { email: "ana@acme.com", status: "would_invite" },
          { email: "bo@acme.com", status: "already_member" },
        ],
      }),
    ).toEqual(["ana@acme.com"]);
  });

  it("reads the numbers of a send refused for want of a seat", () => {
    const race = new CoreError(409, "no seat is free", "no_free_seat", undefined, { needed: 1, free: 0, pending: 2, available: 0, canBuy: true });
    expect(seatShortfall(race)).toEqual({ free: 0, pending: 2, available: 0, needed: 1, canBuy: true });
    expect(seatShortfall(new CoreError(409, "no seat is free", "no_free_seat"))?.needed).toBe(1);
    expect(seatShortfall(new CoreError(409, "changed", "count_changed"))).toBeUndefined();
    expect(seatShortfall(new Error("offline"))).toBeUndefined();
  });
});
