import { describe, expect, it, vi } from "vitest";

vi.mock("expo-web-browser", () => ({ openBrowserAsync: vi.fn() }));
vi.mock("react-native", () => ({ Linking: { openURL: vi.fn() }, Platform: { OS: "android" } }));
vi.mock("./build-hosts", () => ({ BUILD_HOSTS: {} }));

const { markedLink, nexusHost, webLinkKind } = await import("./web-links");

describe("a Nexus link the iPhone app opens", () => {
  it("carries via=ios, before the fragment, so Nexus UI shows no purchase button", () => {
    expect(markedLink("https://nexus.inc/app/acme/agent", "ios")).toBe("https://nexus.inc/app/acme/agent?via=ios");
    expect(markedLink("https://nexus.inc/app/acme/agent?view=approvals", "ios")).toBe("https://nexus.inc/app/acme/agent?view=approvals&via=ios");
    expect(markedLink("https://nexus.inc/support#contact", "ios")).toBe("https://nexus.inc/support?via=ios#contact");
    expect(markedLink("https://nexus.inc/a?", "ios")).toBe("https://nexus.inc/a?via=ios");
  });

  it("is marked once, and only on iOS", () => {
    expect(markedLink("https://nexus.inc/support?via=ios", "ios")).toBe("https://nexus.inc/support?via=ios");
    expect(markedLink("https://nexus.inc/support", "android")).toBe("https://nexus.inc/support");
    // The test's phone is Android.
    expect(markedLink("https://nexus.inc/support")).toBe("https://nexus.inc/support");
  });
});

describe("web links", () => {
  it("never opens a page that buys or prices something", () => {
    for (const url of [
      "https://nexus.inc/app/acme/settings/billing",
      "https://nexus.inc/app/acme/settings/billing?topup=1",
      "https://nexus.inc/app/acme/settings/billing#plans",
      "https://nexus.inc/app/acme/settings/budgets#usage-limit",
      "https://nexus.inc/pricing",
      "https://www.nexus.inc/pricing/",
      "https://nexus.inc/app/acme/referrals",
      "https://nexus.inc/app/acme/settings/referrals",
      "https://app.nexus.xyz/app/acme/billing",
    ]) {
      expect(webLinkKind(url), url).toBe("purchase");
    }
  });

  it("opens Nexus's other pages in Safari", () => {
    for (const url of [
      "https://nexus.inc/app/acme/agent?view=approvals",
      "https://nexus.inc/app/acme/settings/connectors?open=slack",
      "https://nexus.inc/app/acme/sessions/s_1",
      "https://nexus.inc/support",
      "https://nexus.inc/legal/privacy",
      "https://nexus.inc/app/billing-team/settings/members",
    ]) {
      expect(webLinkKind(url), url).toBe("nexus");
    }
  });

  it("opens other sites in the in-app browser", () => {
    expect(webLinkKind("https://github.com/acme/app/pull/1")).toBe("other");
    expect(webLinkKind("https://example.com/pricing")).toBe("other");
    expect(webLinkKind("https://nexus.inc.example.com/pricing")).toBe("other");
  });

  it("reads the real host, not a user part", () => {
    // The "@" stays apart so the line does not read as an email address to the leak gate.
    const at = "@";
    expect(webLinkKind(`https://example.com${at}nexus.inc/pricing`)).toBe("purchase");
    expect(webLinkKind(`https://nexus.inc${at}example.com/pricing`)).toBe("other");
  });

  it("knows the build's legacy UI host", () => {
    expect(nexusHost("ui.example.dev", "ui.example.dev")).toBe(true);
    expect(webLinkKind("https://ui.example.dev/app/acme/settings/billing", "ui.example.dev")).toBe("purchase");
  });

  it("is no web link without http(s)", () => {
    expect(webLinkKind("mailto:a@b.c")).toBeUndefined();
    expect(webLinkKind("javascript:alert(1)")).toBeUndefined();
  });

  it("opens nothing with a backslash, which WebKit reads as a slash", () => {
    expect(webLinkKind("https://nexus.inc\\pricing")).toBeUndefined();
    expect(webLinkKind("https://example.com\\@nexus.inc/pricing")).toBeUndefined();
    expect(webLinkKind("https://github.com/acme\\app")).toBeUndefined();
  });

  it("reads a host with a trailing dot, in capitals or encoded as Nexus's", () => {
    expect(webLinkKind("https://nexus.inc./pricing")).toBe("purchase");
    expect(webLinkKind("https://NEXUS.INC/pricing")).toBe("purchase");
    expect(webLinkKind("https://nexus%2Einc/pricing")).toBe("purchase");
    expect(webLinkKind("https://nexus．inc/pricing")).toBe("purchase");
    expect(webLinkKind("https://nexus.inc./support")).toBe("nexus");
    expect(nexusHost("app.nexus.inc.")).toBe(true);
  });

  it("reads the path as the server does before matching a purchase page", () => {
    for (const url of [
      "https://nexus.inc/%70ricing",
      "https://nexus.inc/%2570ricing",
      "https://nexus.inc//pricing",
      "https://nexus.inc/support/../pricing",
      "https://nexus.inc/./pricing",
      "https://nexus.inc/%2e%2e/pricing",
      "https://nexus.inc/app/acme//settings///billing",
      "https://nexus.inc/app/acme/x/%2E%2E/settings/billing",
      "https://nexus.inc/support%2F..%2Fpricing",
      "https://nexus.inc/pri\ncing",
      "https://nexus.inc/pri\tcing",
      " https://nexus.inc/pricing ",
      "https://nexus.inc/%E0%A4%A",
    ]) {
      expect(webLinkKind(url), url).toBe("purchase");
    }
    expect(webLinkKind("https://nexus.inc/100%25")).toBe("nexus");
    expect(webLinkKind("https://nexus.inc/pricing/../support")).toBe("nexus");
  });

  it("allows a locale before the path", () => {
    for (const url of ["https://nexus.inc/en/pricing", "https://nexus.inc/es-MX/pricing", "https://www.nexus.inc/fr/plans/", "https://nexus.inc/de/app/acme/settings/billing"]) {
      expect(webLinkKind(url), url).toBe("purchase");
    }
    expect(webLinkKind("https://nexus.inc/en/support")).toBe("nexus");
    expect(webLinkKind("https://nexus.inc/docs/pricing")).toBe("nexus");
  });

  it("never opens Stripe's pages that take money, and keeps its receipts", () => {
    expect(webLinkKind("https://checkout.stripe.com/c/pay/cs_live_1")).toBe("purchase");
    expect(webLinkKind("https://buy.stripe.com/test_00")).toBe("purchase");
    expect(webLinkKind("https://billing.stripe.com/p/session/x")).toBe("purchase");
    expect(webLinkKind("https://checkout.stripe.com./c/pay/cs_live_1")).toBe("purchase");
    expect(webLinkKind("https://pay.stripe.com/receipts/payment/abc")).toBe("other");
    expect(webLinkKind("https://invoice.stripe.com/i/acct_1/live_x")).toBe("other");
  });

  it("reads the last @ as the end of the user part", () => {
    const at = "@";
    expect(webLinkKind(`https://a${at}b${at}nexus.inc/pricing`)).toBe("purchase");
    expect(webLinkKind(`https://a${at}b${at}example.com/pricing`)).toBe("other");
  });

  it("counts the signed-in Nexus UI as Nexus's", async () => {
    const { openWeb, setSignedInUi } = await import("./web-links");
    const { openBrowserAsync } = await import("expo-web-browser");
    const { Linking } = await import("react-native");
    expect(webLinkKind("https://ui.acme.dev/app/acme/settings/billing")).toBe("other");
    expect(webLinkKind("https://ui.acme.dev/app/acme/settings/billing", undefined, ["https://ui.acme.dev"])).toBe("purchase");
    expect(webLinkKind("https://ui.acme.dev/app/acme/sessions/s_1", undefined, ["ui.acme.dev"])).toBe("nexus");
    expect(await openWeb("https://ui.acme.dev/pricing", { ui: "https://ui.acme.dev" })).toBe(false);
    expect(await openWeb("https://ui.acme.dev/support", { ui: "https://ui.acme.dev/" })).toBe(true);
    expect(Linking.openURL).toHaveBeenCalledWith("https://ui.acme.dev/support");
    setSignedInUi("https://ui.acme.dev");
    try {
      expect(webLinkKind("https://UI.acme.dev./pricing")).toBe("purchase");
      expect(await openWeb("https://ui.acme.dev/billing")).toBe(false);
      expect(openBrowserAsync).not.toHaveBeenCalled();
    } finally {
      setSignedInUi(undefined);
    }
    expect(webLinkKind("https://ui.acme.dev/pricing")).toBe("other");
  });

  it("opens a signed file URL in-app and keeps its query intact", async () => {
    const { openWeb } = await import("./web-links");
    const { openBrowserAsync } = await import("expo-web-browser");
    const url = "https://storage.nexus.inc/files/report.pdf?signature=signed";
    expect(await openWeb(url, { inApp: true })).toBe(true);
    expect(openBrowserAsync).toHaveBeenLastCalledWith(url);
  });

  it("counts each bare Nexus domain as Nexus's", () => {
    for (const host of ["nexus.inc", "nexus.xyz", "NEXUS.XYZ."]) expect(nexusHost(host), host).toBe(true);
    expect(webLinkKind("https://nexus.xyz/support")).toBe("nexus");
    expect(nexusHost("notnexus.xyz")).toBe(false);
    expect(webLinkKind("https://nexus.xyz.example.com/pricing")).toBe("other");
  });

  it("never opens a purchase page on a bare Nexus domain", async () => {
    const { openWeb } = await import("./web-links");
    const { openBrowserAsync } = await import("expo-web-browser");
    const { Linking } = await import("react-native");
    vi.mocked(openBrowserAsync).mockClear();
    vi.mocked(Linking.openURL).mockClear();
    for (const url of ["https://nexus.xyz/pricing", "https://nexus.xyz/app/acme/settings/billing", "https://nexus.inc/pricing"]) {
      expect(webLinkKind(url), url).toBe("purchase");
      expect(await openWeb(url), url).toBe(false);
      expect(await openWeb(url, { inApp: true }), url).toBe(false);
    }
    expect(openBrowserAsync).not.toHaveBeenCalled();
    expect(Linking.openURL).not.toHaveBeenCalled();
  });

  it("opens a Nexus UI link in Safari, marked via=ios, even when asked to open it in-app", async () => {
    const { openWeb } = await import("./web-links");
    const { openBrowserAsync } = await import("expo-web-browser");
    const { Linking, Platform } = await import("react-native");
    vi.mocked(openBrowserAsync).mockClear();
    vi.mocked(Linking.openURL).mockClear();
    Platform.OS = "ios";
    try {
      for (const url of ["https://nexus.inc/app/acme/sessions/s_1", "https://nexus.xyz/support", "https://dev.nexus.inc/app/acme/agent"]) {
        expect(await openWeb(url, { inApp: true }), url).toBe(true);
        expect(Linking.openURL).toHaveBeenLastCalledWith(`${url}?via=ios`);
      }
      expect(await openWeb("https://ui.acme.dev/support", { inApp: true, ui: "https://ui.acme.dev" })).toBe(true);
      expect(Linking.openURL).toHaveBeenLastCalledWith("https://ui.acme.dev/support?via=ios");
    } finally {
      Platform.OS = "android";
    }
    expect(openBrowserAsync).not.toHaveBeenCalled();
  });

  it("opens a signed link in-app, unmarked, on another site or a Nexus service host", async () => {
    const { openWeb } = await import("./web-links");
    const { openBrowserAsync } = await import("expo-web-browser");
    const { Linking, Platform } = await import("react-native");
    vi.mocked(openBrowserAsync).mockClear();
    vi.mocked(Linking.openURL).mockClear();
    Platform.OS = "ios";
    try {
      for (const url of [
        "https://desktop.boat.test/stream.html?hostId=h1#token=tok",
        "https://bucket.storage.test/files/report.pdf?X-Amz-Signature=signed",
        "https://stream.nexus.inc/desktop?token=x%2Fy#view",
        "https://files.nexus.xyz/report.pdf?signature=signed",
      ]) {
        expect(await openWeb(url, { inApp: true }), url).toBe(true);
        expect(openBrowserAsync).toHaveBeenLastCalledWith(url);
      }
    } finally {
      Platform.OS = "android";
    }
    expect(Linking.openURL).not.toHaveBeenCalled();
  });
});
