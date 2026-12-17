import { describe, expect, it } from "vitest";
import { computerIssue, computerState, issueFix, issueText, issueWords, trustContext, linkStateText, linkStateWords, onlineText, removals, REMOVE_AND_REVOKE, REMOVE_FROM_LIST, removeFromListText, shortComputerName, STATE_DETAIL, STATE_WORDS } from "./computer-status";

describe("what the phone says about each computer", () => {
  it("names a verified computer's state: online, offline, or Remote control off", () => {
    expect(STATE_WORDS[computerState({ enabled: true }, true)]).toBe("Online");
    expect(STATE_WORDS[computerState({ enabled: true }, false)]).toBe("Offline");
    expect(computerState({ enabled: false }, true)).toBe("off");
    expect(STATE_DETAIL.off).toBe("Remote control is off on this computer.");
  });

  it("keeps a computer that does not verify, with its listed name and why", () => {
    expect(computerIssue({ computerId: "c1", runnerDeviceId: "dev_mac", name: " MacBook " }, { reason: "untrusted" }))
      .toEqual({ computerId: "c1", runnerDeviceId: "dev_mac", name: "MacBook", problem: { reason: "untrusted" } });
    expect(computerIssue(null, { reason: "invalid" })).toEqual({ computerId: "", name: "A computer", problem: { reason: "invalid" } });
    expect(computerIssue({ name: 7 }, { reason: "invalid" }).name).toBe("A computer");
  });

  it("keeps a listed expiry only when it is a whole number", () => {
    expect(computerIssue({ computerId: "c1", name: "Mac", expiresAt: 1_000 }, { reason: "untrusted" }).expiresAt).toBe(1_000);
    expect(computerIssue({ computerId: "c1", name: "Mac", expiresAt: "1000" }, { reason: "untrusted" })).not.toHaveProperty("expiresAt");
    expect(computerIssue({ computerId: "c1", name: "Mac", expiresAt: 1.5 }, { reason: "untrusted" })).not.toHaveProperty("expiresAt");
  });

  it("offers Remove from list for an offline computer only, and Remove and revoke for a verified one only", () => {
    expect(removals({ offline: true, listRemoval: true, verified: true })).toEqual(["list", "revoke"]);
    expect(removals({ offline: false, listRemoval: true, verified: true })).toEqual(["revoke"]);
    expect(removals({ offline: true, listRemoval: false, verified: true })).toEqual(["revoke"]);
    // "Can't use from this phone": its listed device is unverified, so only the list changes.
    expect(removals({ offline: true, listRemoval: true, verified: false })).toEqual(["list"]);
    expect(removals({ offline: false, listRemoval: true, verified: false })).toEqual([]);
    expect([REMOVE_FROM_LIST, REMOVE_AND_REVOKE]).toEqual(["Remove from list", "Remove and revoke…"]);
  });

  it("says Remove from list keeps the device, and what to do with an online computer", () => {
    const text = removeFromListText("MacBook");
    expect(text).toContain("MacBook leaves this list.");
    expect(text).toContain("Its device stays trusted and keeps syncing.");
    expect(text).toContain("If Nexus runs on it again, it shows up here again.");
    expect(text).not.toContain("revokes");
    expect(onlineText("MacBook")).toBe("MacBook is online. Quit Nexus on it first, or use Remove and revoke.");
  });

  it("says what fixes each reason", () => {
    expect(issueText({ reason: "organization", tenantId: "t" }, "Acme")).toBe("This computer is signed in to Acme. Switch to it to use this computer.");
    expect(issueText({ reason: "organization", tenantId: "t" })).toContain("another organization");
    expect(issueText({ reason: "unconfirmed" })).toContain("Confirm the device that approved this phone");
    expect(issueText({ reason: "untrusted" })).toContain("Connect them again");
    expect(issueText({ reason: "invalid" })).toContain("Couldn't verify");
    expect(issueWords({ reason: "unconfirmed" })).toBe("Not trusted yet");
  });

  it("gives the next step for an untrusted computer from what this phone knows about trust", () => {
    const untrusted = { reason: "untrusted" } as const;
    const issue = { runnerDeviceId: "dev_mac" };
    // Its device waits for this phone's approval: approve it, whatever else holds.
    const waiting = trustContext(issue, [{ id: "dev_other" }, { id: "dev_mac" }], true);
    expect(issueFix(untrusted, waiting)).toBe("approve");
    expect(issueText(untrusted, undefined, waiting)).toBe("This computer waits for this phone's approval. Approve it in Computers, under Waiting for approval.");
    // Gateway offers its list and this phone has not opted in: say so, and leave the choice to the person.
    const opted = trustContext(issue, [{ id: "dev_other" }], true);
    expect(issueFix(untrusted, opted)).toBe("trust");
    expect(issueText(untrusted, undefined, opted)).toBe("This phone still uses approvals. Approve this computer on a trusted device, or choose Trust Gateway's list in Computers.");
    // Nothing else known: connect them again.
    expect(issueFix(untrusted, trustContext(issue, [], false))).toBe("connect");
    // A listing with no device never matches a waiting one.
    expect(trustContext({}, [{ id: "" }], false).approval).toBe(false);
    // The other reasons keep their step.
    expect(issueFix({ reason: "unconfirmed" }, waiting)).toBe("confirm");
    expect(issueFix({ reason: "invalid" }, waiting)).toBeUndefined();
  });
});

describe("what the phone says about a computer's device link", () => {
  it("names each state in a few words, and in a sentence that says what happens next", () => {
    expect(linkStateWords({ kind: "direct" })).toBe("Online · same network");
    expect(linkStateWords({ kind: "relay" })).toBe("Online");
    expect(linkStateWords({ kind: "asleep" })).toBe("Asleep");
    expect(linkStateText({ kind: "asleep" }, "Studio")).toBe("Asleep — Nexus will reconnect when it wakes.");
    expect(linkStateText({ kind: "error", reason: "revoked" }, "Studio")).toMatch(/^This phone was removed from the computer/);
    expect(linkStateText({ kind: "error", reason: "taken_over" }, "Studio")).toMatch(/^Another Nexus took over this computer/);
    expect(linkStateText({ kind: "error", reason: "remote_control_off" }, "Studio")).toBe("Turn on Remote control on Studio.");
    expect(linkStateText({ kind: "offline" }, "Studio")).toBe("Studio is offline. Open Nexus on it to use it from here.");
  });
});

describe("a computer's name in a chip", () => {
  it("drops a Mac's .local and keeps every other name as it is", () => {
    expect(shortComputerName("Eduardos-MacBook-Pro-2.local")).toBe("Eduardos-MacBook-Pro-2");
    expect(shortComputerName("Studio")).toBe("Studio");
    expect(shortComputerName(".local")).toBe(".local");
  });
});
