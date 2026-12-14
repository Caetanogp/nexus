import * as WebBrowser from "expo-web-browser";
import { Linking, Platform } from "react-native";
import { BUILD_HOSTS } from "./build-hosts";

/**
 * Where a web link opens (App Review 3.1.1 and 5.6). Nexus's own site and Nexus UI have Billing, Buy credits and
 * pricing a tap away, so the app never shows them in its in-app browser, where a purchase would happen inside the app:
 * - `purchase`: a page whose job is to buy or to say what things cost (billing, pricing, plans, credits, referral
 *   rewards), or Stripe's pages that take money. The app does not open it at all.
 * - `nexus`: any other page of Nexus's site or Nexus UI. It opens in Safari, outside the app.
 * - `other`: someone else's site. It opens in the in-app browser.
 */
export type WebLinkKind = "purchase" | "nexus" | "other";

/**
 * A host as WebKit reads it: lower case, percent-decoded, full-width letters and dots folded, no trailing dot
 * (`nexus.inc.` is `nexus.inc`). `undefined` when it does not decode.
 */
function cleanHost(host: string): string | undefined {
  try {
    return decodeURIComponent(host).normalize("NFKC").replace(/[。｡]/g, ".").toLowerCase().replace(/\.$/, "");
  } catch {
    return undefined;
  }
}

/** Nexus's domains: the site and Nexus UI (`nexus.inc`) and the retired `nexus.xyz`. Each counts with its subdomains. */
const NEXUS_DOMAINS = ["nexus.inc", "nexus.xyz"] as const;

/** Nexus's hosts: each Nexus domain, bare or with a subdomain, and the build's legacy UI. */
export function nexusHost(host: string, legacyUi: string | undefined = BUILD_HOSTS.legacyUi): boolean {
  const name = cleanHost(host) ?? host.toLowerCase();
  return NEXUS_DOMAINS.some((domain) => name === domain || name.endsWith(`.${domain}`)) || (!!legacyUi && name === cleanHost(legacyUi));
}

/**
 * Nexus subdomains that serve no Nexus UI page, so no "Buy credits": the API, downloads, and the signed links for
 * cloud desktop streams and session files. A signed link must open as it is: `via=ios` would break its signature.
 */
const NEXUS_SERVICES: ReadonlySet<string> = new Set(["api", "gateway", "agents", "downloads", "storage", "files", "stream"]);

/** A Nexus host that serves no Nexus UI page (`NEXUS_SERVICES`). Any other Nexus host may show Billing. */
function nexusServiceHost(host: string): boolean {
  return NEXUS_DOMAINS.some((domain) => host.endsWith(`.${domain}`) && NEXUS_SERVICES.has(host.slice(0, -domain.length - 1)));
}

/**
 * Stripe's hosts that take money: Checkout, Payment Links and the customer portal. Its receipts (`pay.stripe.com`)
 * and paid invoices (`invoice.stripe.com`) buy nothing, so Billing's receipts still open (`billing-receipts.tsx`).
 */
const STRIPE_PAYS: ReadonlySet<string> = new Set(["checkout.stripe.com", "buy.stripe.com", "billing.stripe.com"]);

/**
 * A path, after an optional locale (`/en`, `/es-MX`) and Nexus UI's `/app/<org>` prefix, that buys something or
 * prices it.
 */
const PURCHASE =
  /^\/(?:[a-z]{2}(?:-[a-z]{2})?\/)?(?:app\/[^/?#]+\/)?(?:settings\/(?:billing|budgets|plans|referrals)|billing|pricing|plans|credits|checkout|upgrade|referrals?)(?:[/?#]|$)/i;

/** The host and the path of an http(s) link, by regex: React Native's `URL` lacks parts of the standard. */
function parts(url: string): { host: string; path: string } | undefined {
  // The user part ends at the last "@", as the URL standard reads it: a link with two "@" goes to the host after the
  // second one.
  const match = /^https?:\/\/(?:[^/?#]*@)?([^/?#:@]+)(?::\d+)?([/?#].*)?$/i.exec(url);
  if (!match) return undefined;
  const rest = match[2] ?? "/";
  return { host: match[1]!, path: rest.startsWith("/") ? rest : `/${rest}` };
}

/**
 * The path as the server reads it: percent-decoded (twice encoded too), `\` as `/`, repeated slashes as one, and `.`
 * and `..` segments resolved, so `/app/x/../pricing` and `//%70ricing` are seen as `/pricing`. `undefined` when it
 * does not decode at all, which counts as a purchase.
 */
function normalPath(path: string): string | undefined {
  const end = path.search(/[?#]/);
  let decoded = end < 0 ? path : path.slice(0, end);
  for (let round = 0; round < 3; round++) {
    let next: string;
    try {
      next = decodeURIComponent(decoded);
    } catch {
      // Only a path that never decodes is refused: `/100%25` decodes once, to `/100%`, and stops there.
      if (round === 0) return undefined;
      break;
    }
    if (next === decoded) break;
    decoded = next;
  }
  const segments: string[] = [];
  for (const segment of decoded.replaceAll("\\", "/").split("/")) {
    if (segment === "" || segment === ".") continue;
    if (segment === "..") segments.pop();
    else segments.push(segment);
  }
  return `/${segments.join("/")}`;
}

/**
 * A link as the URL standard reads it: without control characters and spaces at either end, and without tabs and
 * newlines anywhere, so `pri\ncing` is `pricing`.
 */
function asRead(url: string): string {
  let start = 0;
  let end = url.length;
  while (start < end && url.charCodeAt(start) <= 0x20) start++;
  while (end > start && url.charCodeAt(end - 1) <= 0x20) end--;
  return url.slice(start, end).replace(/[\t\n\r]/g, "");
}

/** The signed-in Nexus UI's host, set by `auth.tsx` (`setSignedInUi`): a UI on another host has Billing too. */
let signedInUi: string | undefined;

/** Counts the signed-in Nexus UI (`ui`, an origin) as Nexus's, for every link the app opens; `undefined` on sign-out. */
export function setSignedInUi(ui: string | undefined) {
  signedInUi = ui ? hostOf(ui) : undefined;
}

/** The host of an origin (`https://ui.example.dev`) or of a bare host name. */
const hostOf = (value: string) => cleanHost(parts(value)?.host ?? value);

/**
 * What kind of page an http(s) link opens; `undefined` for anything else, or for a link read two ways. `extraHosts`:
 * more Nexus UI hosts or origins, such as the signed-in one.
 */
export function webLinkKind(url: string, legacyUi?: string, extraHosts: readonly string[] = []): WebLinkKind | undefined {
  // WebKit reads "\" as "/", so `https://nexus.inc\pricing` would reach pricing: such a link opens nothing.
  if (url.includes("\\")) return undefined;
  const link = parts(asRead(url));
  if (!link) return undefined;
  const host = cleanHost(link.host);
  if (!host) return undefined;
  if (STRIPE_PAYS.has(host)) return "purchase";
  const nexus = nexusHost(host, legacyUi) || [signedInUi, ...extraHosts.map(hostOf)].some((extra) => !!extra && extra === host);
  if (!nexus) return "other";
  const path = normalPath(link.path);
  return path === undefined || PURCHASE.test(path) ? "purchase" : "nexus";
}

/**
 * A Nexus link marked as opened from the iPhone app: `via=ios` in its query, before any `#`. Nexus UI keeps the mark
 * for the browsing session and shows no purchase button while it does, so a page the app opens in Safari is not one
 * tap from buying (App Review 3.1.1). Another OS, or a link that has the mark, stays as it is.
 */
export function markedLink(url: string, os: string = Platform.OS): string {
  if (os !== "ios" || /[?&]via=ios(?:[&#]|$)/.test(url)) return url;
  const hash = url.indexOf("#");
  const [base, fragment] = hash === -1 ? [url, ""] : [url.slice(0, hash), url.slice(hash)];
  return `${base}${base.includes("?") ? (base.endsWith("?") || base.endsWith("&") ? "" : "&") : "?"}via=ios${fragment}`;
}

/**
 * Opens a web page where `webLinkKind` says: Nexus's in Safari, someone else's in the in-app browser, a purchase page
 * nowhere. `ui`: the signed-in Nexus UI's origin, which counts as Nexus's. Resolves `false` when it opened nothing, so
 * a caller can say so. `inApp`: a signed link (a cloud desktop or a session file) opens intact in the in-app browser,
 * also on a Nexus service host (`NEXUS_SERVICES`). A Nexus UI link still opens in Safari: its sidebar has Buy credits.
 * Never rejects.
 */
export async function openWeb(url: string, options: { ui?: string; inApp?: boolean } = {}): Promise<boolean> {
  const kind = webLinkKind(url, undefined, options.ui ? [options.ui] : []);
  if (!kind || kind === "purchase") return false;
  const host = cleanHost(parts(asRead(url))?.host ?? "");
  const nexusUi = kind === "nexus" && !(options.inApp && host && nexusServiceHost(host));
  try {
    if (nexusUi) await Linking.openURL(markedLink(url));
    else await WebBrowser.openBrowserAsync(url);
    return true;
  } catch {
    return false;
  }
}
