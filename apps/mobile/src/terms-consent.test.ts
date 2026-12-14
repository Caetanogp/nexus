import { describe, expect, it } from "vitest";
import { signInDisabled, TERMS_AGREEMENT } from "./terms-consent";

describe("signInDisabled", () => {
  it("keeps every sign-in button off until the person agrees", () => {
    expect(signInDisabled(false, false)).toBe(true);
  });

  it("turns the buttons on once the person agrees", () => {
    expect(signInDisabled(true, false)).toBe(false);
  });

  it("keeps the buttons off while a sign-in runs", () => {
    expect(signInDisabled(true, true)).toBe(true);
    expect(signInDisabled(false, true)).toBe(true);
  });
});

describe("TERMS_AGREEMENT", () => {
  it("names both documents and the content rule App Review asks for", () => {
    expect(TERMS_AGREEMENT).toMatch(/^I agree to the Customer Terms and Privacy Policy\./);
    expect(TERMS_AGREEMENT).toContain("no tolerance for objectionable content or abusive users");
  });
});
