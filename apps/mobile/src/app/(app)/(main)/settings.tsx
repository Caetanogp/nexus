import type { CurrentTenantResponse, SpendResponse } from "@nexus/kit";
import { answersHeldNotice } from "@nexus/kit/held-sessions";
import Constants from "expo-constants";
import { useFocusEffect, type Href } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { StyleSheet, Text, useWindowDimensions } from "react-native";
import { useAuth, useCore, useStored } from "@/auth";
import { keptConsent } from "@/consent-sheet";
import { HeldSessionNotice } from "@/held-session-notice";
import { signInMethodsLink } from "@/links";
import { Footnote, PAGE_GAP, Page, Row, Section } from "@/list";
import { OrgRow } from "@/org-row";
import { OrgSheet } from "@/org-sheet";
import { useOrgs } from "@/org-switcher";
import { orgLabel } from "@/orgs";
import { planLabel, usageLine } from "@/plan";
import { findSettings, settingsFor, type PartKey, type SettingsRow } from "@/settings-map";
import { SettingsProfile } from "@/settings-profile";
import { SettingsSearch, searchHeight } from "@/settings-search";
import { settingsLine } from "@/spend";
import { font, keptAppearance, text, useTheme, type AppearanceChoice } from "@/theme";
import { usePermissions } from "@/use-permissions";
import { usePlan } from "@/use-plan";
import { useSwitchOrg } from "@/use-switch-org";
import { openWeb } from "@/web-links";

// Each part's title, in small capitals over its card. "Account" for You: the profile header above already says whose.
const TITLES: Record<PartKey, string> = { you: "Account", org: "Organization", app: "App" };

const APPEARANCES: { value: AppearanceChoice; label: string }[] = [
  { value: "unspecified", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

/**
 * Profile is the header's page: the list leaves it out, Search finds it. Organizations stays in the list too: the switch
 * row opens a sheet, and the page would otherwise be reachable only from Search (App Review 5.6).
 */
const OPENED_ELSEWHERE = ["/profile"];

/**
 * Settings, a sheet on iPhone as the chat apps present theirs (`settings-sheet.ts`), over the desktop's map (`settings-map.ts`): a search
 * field, who you are (`settings-profile.tsx`, which opens Profile), then Account, Organization and App in small
 * capitals, each a card of one-line rows with their state on the right. The organization leads its card
 * (`org-row.tsx`): a tap opens the sheet of every organization, the ones you were in last first. A row that holds
 * several pages (Preferences, General, People, Model access, Usage) opens the list of them (`settings-group/[key].tsx`).
 * Privacy holds the permission to send chats to AI providers and the crash reports switch (`privacy.tsx`); About holds
 * support, the policies and the version (`about.tsx`). Sign out stays here, at the foot; Delete account is on Profile,
 * the header's page, and Search finds it there (App Review 5.1.1(v)).
 */
export default function Settings() {
  const { name, signOut, ui, agent } = useAuth();
  const core = useCore();
  const theme = useTheme();
  const { fontScale } = useWindowDimensions();
  const spendCache = useStored<SpendResponse>("cache", "spend");
  const { orgs, current, error } = useOrgs();
  const switcher = useSwitchOrg(current);
  const permissions = usePermissions();
  const [picking, setPicking] = useState(false);
  const [query, setQuery] = useState("");
  const [me, setMe] = useState<CurrentTenantResponse | null>(null);
  const [spend, setSpend] = useState<SpendResponse | null>(() => spendCache.load() ?? null);
  // The theme's name and the AI permission on their rows, read again when Settings shows: their pages change them.
  const [look, setLook] = useState(keptAppearance);
  const [aiAllowed, setAiAllowed] = useState(false);
  const [methodsProblem, setMethodsProblem] = useState<string>();
  const openSignInMethods = async (site: string) => {
    setMethodsProblem(undefined);
    // In Safari, marked as from the app, as every Nexus page the app opens: the in-app browser would show Buy credits.
    if (!(await openWeb(signInMethodsLink(site), { ui: site }))) setMethodsProblem("Your account page could not be opened. Try again.");
  };
  useFocusEffect(useCallback(() => {
    setLook(keptAppearance());
    setAiAllowed(!!keptConsent.load()?.length);
  }, []));
  // How the organization pays and what is left of its free start; a member of a company sees no Billing row.
  const { plan, usage } = usePlan();

  useEffect(() => {
    core.me().then(setMe, () => undefined);
    // The budget on the Usage row; without it, the row shows no figure.
    core.spend().then((s) => {
      setSpend(s);
      spendCache.save(s);
    }, () => undefined);
  }, [core, spendCache]);

  const personal = current ? current.kind === "personal" : me?.tenant.kind === "personal";
  // On Free the budget is only a cap: "$99.99 of $100.00 left" would read as money beside a used-up free start.
  const budget = plan.kind === "free" ? "Free" : spend ? settingsLine(spend) : undefined;
  // Assistant only in a build with the agent API.
  const hidden = [...(plan.kind === "unknown" ? ["/billing"] : []), ...(ui ? [] : ["/docs"]), ...(agent ? [] : ["/assistant-settings"])];
  // A page you have no access to in this organization is not shown (Billing to an owner, Usage to an owner or admin).
  const parts = settingsFor({ personal, hidden: [...hidden, ...OPENED_ELSEWHERE], permissions });
  const matches = query.trim()
    ? findSettings(query, settingsFor({ personal, hidden, permissions }), current ? orgLabel(current) : "", personal)
    : null;

  // A row's state on its right, where the phone has one.
  const value: Record<string, string | undefined> = {
    "/settings-group/preferences": APPEARANCES.find((a) => a.value === look)?.label,
    "/appearance": APPEARANCES.find((a) => a.value === look)?.label,
    "/settings-group/usage": budget,
    "/spend": budget,
    "/billing": planLabel(plan),
    "/privacy": aiAllowed ? undefined : "AI asks first",
  };
  // Rows are one line, as the chat apps' are: a row's state sits on its right, and the only line under a name is the
  // free start running out on Billing, which the person must see.
  const detail = (row: SettingsRow) => (row.href === "/billing" && plan.kind === "free" && usage ? usageLine(usage) : undefined);

  const results = matches?.length ? (
    <Section>
      {matches.map((match) => (
        <Row key={match.href} icon={match.icon} bareIcon label={match.label} detail={match.where} href={match.href as Href} />
      ))}
    </Section>
  ) : (
    <Footnote>{`No settings match “${query.trim()}”.`}</Footnote>
  );

  const list = (
    <>
      <SettingsProfile name={name} email={me?.user?.email} />
      {error ? <Footnote tone="danger">{error}</Footnote> : null}
      <HeldSessionNotice admin={answersHeldNotice(current?.role)} org={current?.id} />
      {parts.map((part) => {
        const rows = part.rows.map((row) => (
          <Row
            key={row.href}
            icon={row.icon}
            bareIcon
            label={row.label}
            value={value[row.href]}
            detail={detail(row)}
            detailTone={row.href === "/billing" && usage?.usedUp ? "danger" : undefined}
            href={row.href as Href}
          />
        ));
        if (part.key !== "org") {
          return (
            <Section key={part.key} title={TITLES[part.key]} caps footer={part.key === "you" ? methodsProblem : undefined} footerTone="danger">
              {rows}
              {/* Google, Apple and the email code connect on Nexus UI's account page: the phone signs in through the web. */}
              {part.key === "you" && ui ? (
                <Row
                  key="sign-in-methods"
                  icon="keys"
                  bareIcon
                  label="Sign-in methods"
                  chevron
                  onPress={() => void openSignInMethods(ui)}
                  accessibilityRole="link"
                  accessibilityHint="Opens your account page in Nexus on the web in Safari"
                />
              ) : null}
            </Section>
          );
        }
        // The organization first, its settings under it in the same card.
        return (
          <Section
            key={part.key}
            title={TITLES.org}
            caps
            footer={switcher.problem && !picking ? switcher.problem : undefined}
            footerTone="danger"
          >
            <OrgRow
              key="org"
              current={current}
              logo={me?.tenant.imageUrl}
              count={orgs?.length ?? 0}
              switching={!!switcher.switching}
              onOpen={() => setPicking(true)}
            />
            {rows}
          </Section>
        );
      })}

      {/* Sign out, alone. Delete account is on Profile, where your account is. */}
      <Section>
        <Row label="Sign out" tone="danger" center onPress={signOut} />
      </Section>
      <Text style={[styles.version, { color: theme.tertiary }]} selectable>{`Nexus ${Constants.expoConfig?.version ?? ""}`}</Text>
    </>
  );

  return (
    // One page for both, so the field keeps the keyboard while its results take the list's place. No title: the sheet
    // says where you are. The search waits above the top edge until a pull down brings it (`Page`'s `tuck`).
    <Page tuck={searchHeight(fontScale) + PAGE_GAP}>
      <SettingsSearch query={query} onChange={setQuery} />
      {matches ? results : list}
      {orgs ? (
        <OrgSheet
          visible={picking}
          onClose={() => setPicking(false)}
          orgs={orgs}
          recent={switcher.recent}
          switching={switcher.switching}
          problem={switcher.problem}
          onPick={switcher.pick}
        />
      ) : null}
    </Page>
  );
}

const styles = StyleSheet.create({
  // The app and its version, quiet, at the foot: About has it too, with the policies.
  version: { ...text.caption, fontFamily: font.regular, textAlign: "center", fontVariant: ["tabular-nums"], marginTop: -6 },
});
