import type { ChatSessionSummary } from "@nexus/kit";
import * as Clipboard from "expo-clipboard";
import { router, usePathname } from "expo-router";
import { useDrawerStatus, type DrawerContentComponentProps } from "expo-router/drawer";
import { useCallback, useEffect, useRef, useState, type ComponentProps, type ComponentRef } from "react";
import { Alert, AppState, Keyboard, Platform, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import Reanimated, { FadeIn, FadeOut, useReducedMotion, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { AssistantNavRow } from "@/assistant-nav-row";
import { GlassButton } from "@/glass";
import { useArtifacts, useAuth, useCore, useStored } from "@/auth";
import { CONFIRM_HREF } from "@/code-sessions";
import { sessionHref, useSessionHistory } from "@/session-history";
import { cloudHref } from "@/cloud-sessions";
import { useCloudList } from "@/use-cloud-list";
import { ChatMenu } from "@/chat-menu";
import { keepProjectStart } from "@/connection-intent";
import { assistantPlace, drawerPlaces, mobilePlaceVisibility, opensInDrawer, type DrawerPlace } from "@/drawer-places";
import { DrawerMenuRow } from "@/drawer-shell-menu";
import { activeSession } from "@/drawer-groups";
import { DrawerSessions } from "@/drawer-sessions";
import { initials } from "@/greeting";
import { haptic } from "@/haptics";
import { Icon } from "@/icon";
import { unreadBadge } from "@/inbox";
import { Initial } from "@/list";
import { DURATION, timing } from "@/motion";
import { NavIcon, NavRow } from "@/nav-row";
import { OrgChoices } from "@/org-sheet";
import { useOrgs } from "@/org-switcher";
import { orgLabel } from "@/orgs";
import { ripple } from "@/press";
import { PressScale } from "@/press-scale";
import type { RowAction } from "@/row-menu";
import { SearchPanel } from "@/search-panel";
import { markSettingsSheet } from "@/settings-sheet";
import { Sheet, SheetTitle } from "@/sheet";
import { ACCESSIBILITY_FONT_SCALE } from "@/text-size";
import { font, mono, text, useTheme, type Theme } from "@/theme";
import { useToast } from "@/toast";
import { EdgeFade } from "@/top-bar";
import { useHiddenMobilePlaces } from "@/use-hidden-mobile-places";
import { useSwitchOrg } from "@/use-switch-org";

/** The sessions the drawer loads, to group under Projects and Recent (`drawer-sessions.tsx`), and every running one past them. */
const DRAWER_SESSIONS = 30;
const DRAWER_REFRESH_MS = 10_000;

/** iOS drops a sheet presented while its context menu is still closing: the menu's own sheet waits it out. */
const AFTER_CONTEXT_MENU_MS = Platform.OS === "ios" ? 400 : 0;

/**
 * The drawer: the organization's name (a tap switches it) and Search at the head; the Assistant, Inbox, Artifacts,
 * Customize and More; then Projects and Recents (`drawer-sessions.tsx`). The foot holds you, which opens Settings
 * (your profile, organizations and Sign out live there), and New session.
 * The list scrolls under the head and the foot. All of it loads each time it opens, so a session just had is in the list.
 *
 * A chat has no project.
 * VoiceOver reads the rows in the board's order (P94·E), each with its age, and offers the menu's actions in the rotor.
 */
export function Sidebar({ navigation }: { navigation: DrawerContentComponentProps["navigation"] }) {
  const core = useCore();
  const { name, orgName, uiLink, signOut, agent } = useAuth();
  const theme = useTheme();
  const toast = useToast();
  const insets = useSafeAreaInsets();
  const reduceMotion = useReducedMotion();
  const [panel, setPanel] = useState<"organizations" | "search" | "more" | null>(null);
  const openPanel = (next: NonNullable<typeof panel>) => {
    haptic("tap");
    setPanel(next);
  };
  const opened = useDrawerStatus() === "open";
  const drawerScroll = useRef<ComponentRef<typeof ScrollView>>(null);
  const [dragLocked, setDragLocked] = useState(false);
  useEffect(() => {
    if (!opened) setPanel(null);
  }, [opened]);
  const pathname = usePathname();
  const { orgs, current, error: orgError, unreachable, refresh: refreshOrganizations } = useOrgs(opened);
  const switcher = useSwitchOrg(current);
  const artifacts = useArtifacts();
  // What is unread in the inbox, read each time the drawer opens. The count from last time shows until then, so it does
  // not pop in while the drawer slides; none shows when it does not load.
  const unreadCache = useStored<string>("cache", "inbox-unread");
  const [unread, setUnread] = useState<string | undefined>(() => unreadCache.load());
  useEffect(() => {
    if (!opened) return;
    let active = true;
    // The drawer stays mounted: the inbox may have changed the count since.
    setUnread(unreadCache.load());
    artifacts.notifications({ unread: true }).then(
      (page) => {
        if (!active) return;
        const badge = unreadBadge(page.items.length, !!page.nextCursor);
        setUnread(badge);
        if (badge) unreadCache.save(badge);
        else unreadCache.remove();
      },
      () => { if (active) setUnread(undefined); },
    );
    return () => { active = false; };
  }, [opened, artifacts, unreadCache]);
  const history = useSessionHistory(core, DRAWER_SESSIONS, false, activeSession);
  // Cloud sessions the session server does not serve; the ones it serves are in `history`.
  const cloud = useCloudList(core, opened);
  const [menu, setMenu] = useState<{ chat: ChatSessionSummary; start: "rename" | "delete" } | null>(null);
  // The head and foot float over the list; it scrolls under them.
  const [head, setHead] = useState(0);
  const [foot, setFoot] = useState(0);

  const load = history.refresh;
  const refresh = history.refreshQuiet;
  const refreshCloud = cloud.refresh;
  useEffect(() => {
    if (!opened) return;
    const tick = (readAhead = false) => { if (AppState.currentState === "active") { refresh(readAhead); refreshCloud(); } };
    tick(true);
    const timer = setInterval(() => tick(), DRAWER_REFRESH_MS);
    const foreground = AppState.addEventListener("change", () => tick());
    return () => { clearInterval(timer); foreground.remove(); };
  }, [opened, refresh, refreshCloud]);

  const go = (to: Parameters<typeof router.push>[0], chat = false) => {
    Keyboard.dismiss();
    haptic("tap");
    if (chat) {
      navigation.closeDrawer();
      router.replace(to);
    } else {
      // Keep the drawer and its reading position under the page: Back returns to it.
      setPanel(null);
      router.push(to);
    }
  };
  const newSession = () => go({ pathname: "/session/[id]", params: { id: "new" } }, true);
  const onScreen = (chat: ChatSessionSummary) => pathname === `/session/${chat.id}`;
  const onNewSession = pathname === "/" || pathname === "/session/new";
  const appRowsHidden = panel !== null;
  const canSwitch = (orgs?.length ?? 0) > 1;
  const personal = current ? current.kind === "personal" : orgName === "Personal";
  const role = current?.role ?? (personal ? "owner" : undefined);
  const account = current ? orgLabel(current) : orgName || "Nexus";
  // Settings is a page sheet on iPhone, as Claude's and ChatGPT's are, and a full-screen page on Android (`settings-sheet.ts`).
  const openSettings = () => {
    markSettingsSheet();
    go("/settings");
  };

  // P43's undo: archived at once, and a toast that puts it back.
  const archive = (chat: ChatSessionSummary) => {
    history.remove({ source: "chat", id: chat.id });
    if (onScreen(chat)) newSession();
    core.updateChatSession(chat.id, { archived: true }).then(
      () => {
        load();
        toast({
          text: `Archived “${chat.title || "Untitled"}”`,
          haptic: "success",
          icon: "archive",
          action: { label: "Undo", onPress: () => void core.updateChatSession(chat.id, { archived: false }).then(load, () => undefined) },
        });
      },
      (e: Error) => {
        void load();
        haptic("error");
        Alert.alert("Couldn't archive it", e.message);
      },
    );
  };
  const copyLink = (link: string) =>
    Clipboard.setStringAsync(link).then(
      () => toast({ text: "Link copied", icon: "link" }),
      (e: Error) => Alert.alert("Couldn't copy the link", e.message),
    );
  const openStep = (chat: ChatSessionSummary, start: "rename" | "delete") => setTimeout(() => setMenu({ chat, start }), AFTER_CONTEXT_MENU_MS);
  // Chat mutations use the Gateway session API.
  const actions = (chat: ChatSessionSummary): RowAction[] => {
    const link = uiLink?.(`/sessions/${chat.id}`);
    const rename: RowAction = { key: "rename", label: "Rename", icon: { ios: "pencil", android: "edit" }, onPress: () => openStep(chat, "rename") };
    const copy: RowAction | null = link ? { key: "copy", label: "Copy link", icon: { ios: "link", android: "link" }, onPress: () => void copyLink(link) } : null;
    const archiveIt: RowAction = { key: "archive", label: "Archive", icon: { ios: "archivebox", android: "archive" }, onPress: () => archive(chat) };
    const remove: RowAction = { key: "delete", label: "Delete", icon: { ios: "trash", android: "delete" }, destructive: true, onPress: () => openStep(chat, "delete") };
    return copy ? [rename, copy, archiveIt, remove] : [rename, archiveIt, remove];
  };

  const hiddenPlaces = useHiddenMobilePlaces(opened);
  const assistant = assistantPlace(agent);
  const assistantVisibility = mobilePlaceVisibility("assistant", hiddenPlaces, role);
  // The places, one short strip of tiles under New and Search, so the sessions start right after them: Inbox (with its
  // unread count), then the drawer's places (`drawer-places.ts`). More opens Archived and help.
  const strip: StripPlace[] = [
    { key: "inbox", label: "Inbox", icon: "inbox", badge: unread, selected: pathname === "/inbox", onPress: () => go("/inbox") },
    ...drawerPlaces().flatMap((place: DrawerPlace): StripPlace[] => {
      const visibility = mobilePlaceVisibility(place.id, hiddenPlaces, role);
      if (visibility === "hidden") return [];
      return [{
        key: place.id,
        label: place.label,
        icon: place.icon,
        hiddenForMembers: visibility === "owner",
        selected: pathname === place.href,
        onPress: () => place.id === "more" ? openPanel("more") : go(place.href),
        hint: place.id === "more" ? "Archived sessions and help" : undefined,
      }];
    }),
  ];

  return (
    <View style={[styles.sidebar, { backgroundColor: theme.sidebar }]} accessibilityRole="menu">
      <ScrollView
        ref={drawerScroll}
        scrollEnabled={!dragLocked}
        pointerEvents={appRowsHidden ? "none" : "auto"}
        accessibilityElementsHidden={appRowsHidden}
        importantForAccessibility={appRowsHidden ? "no-hide-descendants" : "auto"}
        style={styles.scroll}
        // Clear of the head's fade at rest, so the first row's fill shows whole; the fade only covers what scrolls up.
        contentContainerStyle={{ paddingTop: head + HEAD_FADE, paddingBottom: foot + 8 }}
        scrollIndicatorInsets={{ top: head, bottom: foot }}
      >
        {/* The Assistant's row with its states (A21·c): unread, thinking, needs you (`assistant-nav-row.tsx`). */}
        {assistant && agent && assistantVisibility !== "hidden" ? (
          <AssistantNavRow
            agent={agent}
            opened={opened}
            label={assistant.label}
            hiddenForMembers={assistantVisibility === "owner"}
            selected={pathname === assistant.href}
            onPress={() => go(assistant.href, true)}
          />
        ) : null}
        {/* The places, one row each: New session waits at the foot and Search in the head. */}
        {strip.map((place) => (
          <NavRow
            key={place.key}
            leading={<NavIcon name={place.icon} />}
            label={place.label}
            badge={place.badge}
            detail={place.hiddenForMembers ? "Hidden for members" : undefined}
            selected={place.selected}
            onPress={place.onPress}
            accessibilityLabel={[place.label, place.hiddenForMembers ? "Hidden for members" : undefined, place.badge ? `${place.badge} unread` : undefined].filter(Boolean).join(", ")}
            accessibilityHint={place.hint}
          />
        ))}

        <DrawerSessions
          sessions={history.sessions}
          cloud={cloud.rows}
          cloudStale={!!cloud.error}
          onRetryCloud={cloud.refresh}
          currentCloud={(row) => pathname === `/cloud-sessions/${row.sessionId ?? row.machineId}`}
          onOpenCloud={(row) => go(cloudHref(row))}
          drawerOpen={opened && !appRowsHidden}
          drawerScroll={drawerScroll}
          onDragLock={setDragLocked}
          head={head + HEAD_FADE}
          foot={foot}
          titles={history.titles}
          error={history.error}
          unconfirmed={history.approver ? history.approver.name : undefined}
          onConfirm={() => go(CONFIRM_HREF)}
          loading={history.loading}
          more={history.more}
          onRefresh={history.refresh}
          current={(session) => pathname === `/session/${session.id}`}
          onOpen={(session) => go(sessionHref(session), true)}
          onSeeAll={() => go("/chats")}
          onLocked={() => go({ pathname: "/chats", params: { locked: "1" } })}
          onSyncedDeleted={(id, title) => {
            history.remove({ source: "synced", id });
            if (pathname === `/session/${id}`) newSession();
            history.refresh();
            toast({ text: `Deleted synced copy of “${title}”`, haptic: "success" });
          }}
          onNewProject={(computer, name) => {
            const projectStart = keepProjectStart(core, computer, name);
            go({ pathname: "/session/[id]", params: { id: "new", computer, projectStart } }, true);
          }}
          chatActions={actions}
        />
      </ScrollView>

      {/* The head: the organization's name, large, which switches it when you have several, and a round Search. */}
      <View pointerEvents={appRowsHidden ? "none" : "auto"} accessibilityElementsHidden={appRowsHidden} importantForAccessibility={appRowsHidden ? "no-hide-descendants" : "auto"} style={[styles.head, { paddingTop: insets.top + 8 }]} onLayout={(e) => setHead(e.nativeEvent.layout.height)}>
        <EdgeFade color={theme.sidebar} edge="top" style={[StyleSheet.absoluteFill, { bottom: -HEAD_FADE }]} />
        {/* The organization you are in, as a switch: its logo or initial, its name, and ⌃⌄ when you are in several.
            One tap opens the list of them (`org-sheet.tsx`), the ones you were in last first. */}
        <PressScale
          hostStyle={styles.titleHost}
          style={styles.titleButton}
          onPress={() => openPanel("organizations")}
          disabled={!canSwitch}
          accessibilityRole={canSwitch ? "button" : "header"}
          accessibilityLabel={canSwitch ? `Organization, ${account}` : account}
          accessibilityHint={canSwitch ? "Switches organization" : undefined}
          accessibilityState={{ disabled: !canSwitch, expanded: panel === "organizations" }}
        >
          <Initial name={account} size={30} logo={personal ? undefined : current?.imageUrl} />
          {/* A long name shrinks to fit, down to three quarters, before it truncates. */}
          <Text style={[styles.title, { color: theme.foreground }]} numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.75} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>
            {account}
          </Text>
          {canSwitch ? <Icon name="updown" size={13} color={theme.muted} /> : null}
        </PressScale>
        <GlassButton label="Search" hint="Searches your sessions" onPress={() => setPanel("search")}>
          <Icon name="search" size={19} color={theme.foreground} />
        </GlassButton>
      </View>

      {/* The foot floats over the list: you, round, for the account menu (Settings, organizations, sign out), and New session. */}
      <View pointerEvents={appRowsHidden ? "none" : "auto"} accessibilityElementsHidden={appRowsHidden} importantForAccessibility={appRowsHidden ? "no-hide-descendants" : "auto"} style={[styles.foot, { paddingBottom: Math.max(insets.bottom, 12) }]} onLayout={(e) => setFoot(e.nativeEvent.layout.height)}>
        <EdgeFade color={theme.sidebar} edge="bottom" style={[StyleSheet.absoluteFill, { top: -28 }]} />
        {/* You, which opens Settings: your profile, organizations and Sign out all live there. Yours, never the
            account's letter: without a name, a person. */}
        <GlassButton label={[name || "Account", "Settings"].join(", ")} hint="Your profile, organizations and sign out" onPress={openSettings}>
          {initials(name) ? (
            <Text style={[styles.avatarText, { color: theme.foreground }]} allowFontScaling={false}>{initials(name)}</Text>
          ) : (
            <Icon name="person" size={18} color={theme.foreground} />
          )}
        </GlassButton>
        {/* New session, the one filled control: sized to its words, on the right. */}
        <PressScale
          style={[styles.newButton, { backgroundColor: theme.primary }, IOS ? styles.newShadow : styles.newElevation]}
          onPress={newSession}
          accessibilityRole="button"
          accessibilityLabel="New session"
          accessibilityState={{ selected: onNewSession }}
        >
          <Icon name="plus" size={16} color={theme.onPrimary} />
          <Text style={[styles.newText, { color: theme.onPrimary }]} numberOfLines={1} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>New session</Text>
        </PressScale>
      </View>

      {panel === "search" ? (
        <Reanimated.View
          style={[StyleSheet.absoluteFill, { backgroundColor: theme.sidebar, transformOrigin: "top right" }]}
          entering={reduceMotion ? FadeIn.duration(120) : searchEntering}
          exiting={FadeOut.duration(DURATION.exit)}
          accessibilityViewIsModal
        >
          <SearchPanel
            recentSessions={history.sessions} recentTitles={history.titles} recentError={history.error} cloudRows={cloud.rows}
            onClose={() => {
              Keyboard.dismiss();
              setPanel(null);
            }}
            onNavigate={(href) => go(href, opensInDrawer(href))}
          />
        </Reanimated.View>
      ) : null}

      <ChatMenu
        chat={menu?.chat ?? null}
        start={menu?.start}
        onClose={() => setMenu(null)}
        onChanged={history.refresh}
        onRemoved={(id) => {
          history.remove({ source: "chat", id });
          // Deleted while on screen: a new session takes its place.
          if (pathname === `/session/${id}`) newSession();
        }}
        onError={(message) => Alert.alert("Couldn't do that", message)}
      />
      <Sheet visible={panel === "organizations" || panel === "more"} onClose={() => setPanel(null)}>
        {panel === "more" ? (
          <>
            <SheetTitle>More</SheetTitle>
            <DrawerMenuRow icon="archive" label="Archived" onPress={() => go("/archived")} />
            <DrawerMenuRow icon="info" label="Help and feedback" onPress={() => go("/settings-group/more")} />
          </>
        ) : panel === "organizations" ? (
          <OrgChoices
            orgs={orgs ?? []}
            visible
            onClose={() => setPanel((current) => current === "organizations" ? null : current)}
            switching={switcher.switching}
            problem={switcher.problem || orgError}
            loading={!orgs && !orgError}
            offline={unreachable}
            onEnrollmentClosed={refreshOrganizations}
            recent={switcher.recent}
            onPick={switcher.pick}
          />
        ) : null}
      </Sheet>
    </View>
  );
}

type StripPlace = {
  key: string;
  label: string;
  icon: ComponentProps<typeof NavIcon>["name"];
  /** The inbox's unread count, in a pill on the tile's corner. */
  badge?: string;
  /** An owner sees a place hidden for members, marked so on the tile. */
  hiddenForMembers?: boolean;
  selected: boolean;
  onPress: () => void;
  hint?: string;
};

const SEARCH_ENTER = timing(DURATION.base);
const SEARCH_FADE = timing(DURATION.fast);

const searchEntering = () => {
  "worklet";
  return {
    initialValues: { opacity: 0, transform: [{ translateX: 16 }, { translateY: 6 }, { scale: 0.96 }] },
    animations: {
      opacity: withTiming(1, SEARCH_FADE),
      transform: [{ translateX: withTiming(0, SEARCH_ENTER) }, { translateY: withTiming(0, SEARCH_ENTER) }, { scale: withTiming(1, SEARCH_ENTER) }],
    },
  };
};

const ANDROID = Platform.OS === "android";
const IOS = Platform.OS === "ios";
/** How far the head's fade reaches below it, over the list as it scrolls up. */
const HEAD_FADE = 8;
// The head: the organization's name in DM Sans's display cut, 24 pt (it shrinks to fit a long name), and Search as a
// 44 pt round glass button. The foot: you as the same glass button, and New session, a 44 pt pill sized to its words.
// The rows' text starts 20 pt in; the head's title and the foot's buttons line up with it.
const styles = StyleSheet.create({
  sidebar: { flex: 1 },
  scroll: { flex: 1, paddingHorizontal: 8 },
  // 16 pt in, so the 30 pt mark centres on the rows' 22 pt icons (20 pt in): the head and the list share one column.
  head: { position: "absolute", top: 0, left: 0, right: 0, flexDirection: "row", alignItems: "center", gap: 12, paddingLeft: 16, paddingRight: 16, paddingBottom: 8 },
  titleHost: { flex: 1, minWidth: 0 },
  // The mark 10 pt from its name, the ⌃⌄ 6 pt after it: they read as one control.
  titleButton: { flexDirection: "row", alignItems: "center", gap: 10, minHeight: 44, alignSelf: "flex-start", maxWidth: "100%" },
  title: { fontSize: 22, lineHeight: 28, fontFamily: font.display, letterSpacing: -0.3, flexShrink: 1, marginRight: -4 },
  pressed: { opacity: 0.6 },
  foot: { position: "absolute", left: 0, right: 0, bottom: 0, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12, paddingHorizontal: 16, paddingTop: 8 },
  avatarText: { fontFamily: font.medium, fontSize: 14, letterSpacing: 0.2 },
  // The trailing icon side 2 pt tighter, so the plus and its words read centred.
  newButton: { height: 44, borderRadius: 22, flexDirection: "row", alignItems: "center", gap: 6, paddingLeft: 14, paddingRight: 18 },
  // A soft lift, so the pill floats over the list as it scrolls under it; Android raises it as Material's FAB.
  newShadow: { shadowColor: "#000000", shadowOpacity: 0.18, shadowRadius: 12, shadowOffset: { width: 0, height: 4 } },
  newElevation: { elevation: 3 },
  newText: { ...text.secondary, fontFamily: font.medium },
});
