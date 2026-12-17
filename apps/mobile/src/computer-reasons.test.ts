import { CoreError } from "@nexus/kit";
import { describe, expect, it } from "vitest";
import { COMPUTERS_UNREADABLE, computersNotFound, CONTROL_OFF, controlOffText, GATEWAY_TOO_OLD, policyText, REFUSED_FALLBACK, refusedText } from "./computer-reasons";
import { shownError } from "./shown-error";

describe("why the computer refused a command", () => {
  it("names the command's own reason, then a control reason, and falls back to the session", () => {
    expect(refusedText("unknown_thread")).toBe("The computer doesn't have this session anymore.");
    expect(refusedText("invalid_action")).toBe("The computer couldn't read this command. Update Nexus on the computer.");
    expect(refusedText("duplicate")).toBe("The computer already refused this command once. The session says why.");
    // `unavailable` is both: the command's words win.
    expect(refusedText("unavailable")).toBe("The computer couldn't take the command just now. Try again.");
    expect(refusedText("ended")).toBe("This session ended on the computer. Start a new one to keep going.");
    expect(refusedText("refused")).toBe(REFUSED_FALLBACK);
    expect(refusedText(undefined)).toBe(REFUSED_FALLBACK);
    // A code that names an object's own property is not a reason.
    expect(refusedText("constructor")).toBe(REFUSED_FALLBACK);
  });
});

describe("why a session's control is off", () => {
  it("names the computer's reason, and says to turn Remote control on otherwise", () => {
    expect(controlOffText("not_allowed")).toBe("This computer doesn't take commands from this phone. Allow it in Settings › Devices on the computer.");
    expect(controlOffText("policy")).toBe("Your organization's session policy doesn't allow Remote control. An org admin can change it.");
    expect(controlOffText("not_ready")).toBe("This session isn't ready for commands yet. Try again in a moment.");
    expect(controlOffText("control_off")).toBe(CONTROL_OFF);
    expect(controlOffText("something_new")).toBe(CONTROL_OFF);
    expect(controlOffText(undefined)).toBe(CONTROL_OFF);
  });
});

describe("an organization policy from Gateway", () => {
  it("names the policy and that an org admin can change it, wherever the phone shows the error", () => {
    const never = new CoreError(403, "content policy is never", "content_policy_never");
    const viewer = new CoreError(403, "web viewer off", "web_session_viewer_off");
    expect(policyText(never)).toBe("Your organization's session policy keeps sessions on each computer. An org admin can change it.");
    expect(policyText(viewer)).toBe("Your organization turned off viewing sessions in a browser. An org admin can change it.");
    expect(policyText(new CoreError(403, "role required", "role_required"))).toBeUndefined();
    expect(policyText(new Error("content_policy_never"))).toBeUndefined();
    expect(shownError(never)).toBe(policyText(never));
  });
});

describe("a 404 on the computers list", () => {
  it("asks to update Gateway only when it lacks the route", () => {
    expect(computersNotFound(new CoreError(404, "no such endpoint", "not_found"))).toBe(GATEWAY_TOO_OLD);
    expect(computersNotFound(new CoreError(404, "Not found", "not_found"))).toBe(COMPUTERS_UNREADABLE);
    expect(computersNotFound(new CoreError(403, "no such endpoint", "forbidden"))).toBeUndefined();
    expect(computersNotFound(new Error("no such endpoint"))).toBeUndefined();
  });
});
