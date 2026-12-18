import type { ChatSessionSummary } from "@nexus/kit";
import * as Clipboard from "expo-clipboard";
import { Stack, router, useFocusEffect, useIsFocused, useLocalSearchParams, type Href } from "expo-router";
import { useCallback, useMemo, useState } from "react";
import { ActivityIndicator, Platform, Pressable, ScrollView, SectionList, StyleSheet, Text, View, useWindowDimensions } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { spokenAgo } from "@/ago";
import { useAuth, useCore, useStored } from "@/auth";
import { ChatMenu } from "@/chat-menu";
import type { DrawerOrganization } from "@/drawer-organization";
import { CONFIRM_HREF, confirmLabel, UNCONFIRMED_TEXT } from "@/code-sessions";
import { useCloudRowActions } from "@/cloud-row-menu";
import { cloudHref, STALE, type CloudListRow } from "@/cloud-sessions";
import { allEntries, drawerAgents, entrySections, filterCloudSessions, filterDrawerSessions, lockedSession, stateWord, type DrawerEntry } from "@/drawer-groups";
import { CONFIRM_FIRST } from "@/recovery-unlock";
import { useCloudList } from "@/use-cloud-list";
import { Glass } from "@/glass";
import { haptic } from "@/haptics";
import { Icon } from "@/icon";
import { NavIcon, NavRow, SessionMark, SUBSESSION_INDENT } from "@/nav-row";
import { PressScale } from "@/press-scale";
import { ProviderMark } from "@/provider-mark";
import { sessionDetail, sessionHref, sessionKey, sessionTitle, useSessionHistory, type UnifiedSession } from "@/session-history";
import { RowMenu, type RowAction } from "@/row-menu";
import { SearchPanel } from "@/search-panel";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { SwipeActions, type SwipeAction } from "@/swipe-actions";
import { ACCESSIBILITY_FONT_SCALE } from "@/text-size";
import { useToast } from "@/toast";
import { useSessionPins } from "@/use-session-pins";
import { font, text, useTheme } from "@/theme";

/** The agents' marks in the filter, as their providers draw them. */
const AGENT_MARKS = new Map<string, string>([
  ["claude", "anthropic/claude"], ["claude-code", "anthropic/claude"],
  ["codex", "openai/codex"], ["nexus", "nexus/auto"], ["gemini-cli", "google/gemini"],
]);

/** A row's action that opens a sheet waits for the long-press menu to close: iOS's context menu, Android's sheet. */
const AFTER_ROW_MENU_MS = Platform.OS === "ios" ? 400 : 250;

/** A row's second line: what it does now, and when it last moved ("Working · 3 minutes ago", "Yesterday"). */
const when = (word: string | null, at: string) => {
  const age = spokenAgo(at);
  const ago = /^\d/.test(age) ? `${age} ago` : age;
  return word ? `${word} · ${ago}` : ago.charAt(0).toUpperCase() + ago.slice(1);
};

/**
 * Recents, from the drawer's View all: every session, newest first, under Needs you, Running, Done today, Yesterday and
 * Earlier. A row is what the session is (code or a chat), its title, its state and age under it, and its mark on the
 * right while it works or needs you. The ••• menu shows All or Mine, filters by agent and opens Archived; the drawer
 * stays a short list. Search and New session float at the foot.
 */
export default function Sessions() {
  const core = useCore();
  const { uiLink } = useAuth();
  const theme = useTheme();
  const focused = useIsFocused();
  const toast = useToast();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const layout = useStored<DrawerOrganization>("choice", "session-organization");
  const pins = useSessionPins(core, focused, layout.load()?.pinned ?? []);
  const [scope, setScope] = useState<"all" | "mine">("all");
  const [agent, setAgent] = useState<string | null>(null);
  // From the drawer's "N locked sessions" row: only the sessions this phone cannot open.
  const locked = useLocalSearchParams<{ locked?: string }>().locked === "1";
  const [options, setOptions] = useState(false);
  const history = useSessionHistory(core, 50, scope === "all");
  const [menu, setMenu] = useState<{ chat: ChatSessionSummary; start: "rename" | "delete" } | null>(null);
  const [searching, setSearching] = useState(false);
  // Cloud sessions the session server does not serve; the ones it serves are in `history`.
  const cloud = useCloudList(core, focused);
  const cloudActions = useCloudRowActions(pins);
  useFocusEffect(useCallback(() => { history.refresh(); }, [history.refresh]));
  const agents = drawerAgents(history.sessions, cloud.rows);
  const sections = useMemo(() => {
    const sessions = filterDrawerSessions(history.sessions, agent ?? "");
    if (locked) return entrySections(allEntries(sessions.filter((session) => lockedSession(session, history.titles)), history.titles));
    // Cloud sessions belong to the signed-in person, so they appear in both Mine and All.
    const cloudSessions = filterCloudSessions(cloud.rows, agent ?? "");
    return entrySections(allEntries(sessions, history.titles, cloudSessions));
  }, [history.sessions, history.titles, cloud.rows, agent, locked]);
  const open = (href: Href) => {
    haptic("tap");
    router.dismissTo(href);
  };
  const newSession = () => open({ pathname: "/session/[id]", params: { id: "new" } });
  const pinAction = (item: Pick<UnifiedSession, "source" | "id">) => {
    if (!pins.available) return;
    const pinned = pins.keys.includes(sessionKey(item));
    return { label: pinned ? "Unpin" : "Pin", onPress: () => { haptic("selection"); pins.set(item.source, item.id, !pinned); } };
  };
  const archive = (chat: ChatSessionSummary) => {
    history.remove({ source: "chat", id: chat.id });
    const update = (archived: boolean) => core.updateChatSession(chat.id, { archived }).then(history.refresh);
    const failed = () => { history.refresh(); toast({ text: "Couldn’t change archive status.", haptic: "error" }); };
    void update(true).then(() => toast({
      text: `Archived “${chat.title || "Untitled"}”`, icon: "archive", haptic: "success",
      action: { label: "Undo", onPress: () => { void update(false).catch(failed); } },
    }), failed);
  };
  const copyLink = (link: string) => Clipboard.setStringAsync(link).then(
    () => toast({ text: "Link copied", icon: "link" }),
    () => toast({ text: "Couldn’t copy the link.", haptic: "error" }),
  );
  // Rename and Delete go on in the chat's sheet, once the long-press menu has closed.
  const openStep = (chat: ChatSessionSummary, start: "rename" | "delete") => setTimeout(() => setMenu({ chat, start }), AFTER_ROW_MENU_MS);
  const chatActions = (chat: ChatSessionSummary): RowAction[] => {
    const link = uiLink?.(`/sessions/${chat.id}`);
    return [
      { key: "rename", label: "Rename", icon: { ios: "pencil", android: "edit" }, onPress: () => openStep(chat, "rename") },
      ...(link ? [{ key: "copy", label: "Copy link", icon: { ios: "link", android: "link" }, onPress: () => void copyLink(link) } satisfies RowAction] : []),
      { key: "archive", label: "Archive", icon: { ios: "archivebox", android: "archive" }, onPress: () => archive(chat) },
      { key: "delete", label: "Delete", icon: { ios: "trash", android: "delete" }, destructive: true, onPress: () => openStep(chat, "delete") },
    ];
  };
  const filtered = scope === "mine" || agent !== null || locked;
  const choose = (next: () => void) => { haptic("selection"); next(); setOptions(false); };

  if (searching) return <SearchPanel recentSessions={history.sessions} recentTitles={history.titles} recentError={history.error} cloudRows={cloud.rows} onClose={() => setSearching(false)} onNavigate={open} />;

  const row = (entry: DrawerEntry) => {
    if (entry.kind === "cloud") {
      const children = entry.children;
      // A subsession sits under its root, one icon column in, and says what it is in place of "Cloud" (P-154). Its
      // long press and swipe are a chat row's, for a cloud session (`cloud-row-menu.tsx`).
      const cloudRow = (row: CloudListRow, child: boolean) => {
        const word = row.starting ? "Starting" : stateWord(row.state);
        const second = [when(word, row.updatedAt), child ? null : row.project].filter(Boolean).join(" · ");
        const actions = cloudActions.actions(row, child ? [] : children);
        const swipe = cloudActions.swipe(row, { pin: { color: theme.swipeMore }, archive: { color: theme.swipeArchive } });
        return (
          <View key={row.key} style={[child ? styles.child : undefined, { backgroundColor: theme.grouped }]}>
            <SwipeActions actions={swipe}>
              <View style={{ backgroundColor: theme.grouped }}>
                <RowMenu title={row.title} actions={actions}>{(onLongPress) => (
                  <NavRow
                    leading={<NavIcon name="agents" />}
                    label={row.title}
                    detail={second}
                    trailing={row.state === "idle" ? undefined : <SessionMark state={row.state} />}
                    onPress={() => { haptic("tap"); router.push(cloudHref(row)); }}
                    onLongPress={onLongPress}
                    accessibilityLabel={[row.title, child ? "Subsession" : "Cloud", second].filter(Boolean).join(", ")}
                    accessibilityActions={actions.map(({ key, label }) => ({ name: key, label }))}
                    onAccessibilityAction={({ nativeEvent }) => actions.find(({ key }) => key === nativeEvent.actionName)?.onPress()}
                  />
                )}</RowMenu>
              </View>
            </SwipeActions>
          </View>
        );
      };
      return <>{cloudRow(entry.cloud, false)}{entry.children.map((child) => cloudRow(child, true))}</>;
    }
    const item = entry.session;
    const title = sessionTitle(item, history.titles);
    const second = when(stateWord(entry.state), item.updatedAt);
    const pin = pinAction(item);
    const chat = item.source === "chat" ? item.chat : null;
    const swipe: SwipeAction[] = [
      ...(pin ? [{ key: "pin", icon: "pin" as const, color: theme.swipeMore, ...pin }] : []),
      ...(chat ? [{ key: "archive", label: "Archive", icon: "archive" as const, color: theme.swipeArchive, onPress: () => archive(chat) }] : []),
    ];
    // The drawer's menu, on a long press only: Pin, then a chat's Rename, Copy link, Archive and Delete.
    const actions: RowAction[] = [
      ...(pin ? [{ key: "pin", icon: { ios: "pin", android: "push_pin" }, ...pin } satisfies RowAction] : []),
      ...(chat ? chatActions(chat) : []),
    ];
    const draw = (onLongPress?: () => void) => (
      <NavRow
        leading={<NavIcon name={chat ? "comment" : "agents"} />}
        label={title}
        detail={second}
        trailing={entry.state === "idle" ? undefined : <SessionMark state={entry.state} />}
        onPress={() => open(sessionHref(item))}
        onLongPress={onLongPress}
        accessibilityLabel={[title, sessionDetail(item, history.titles), second].filter(Boolean).join(", ")}
        accessibilityActions={actions.map(({ key, label }) => ({ name: key, label }))}
        onAccessibilityAction={({ nativeEvent }) => actions.find(({ key }) => key === nativeEvent.actionName)?.onPress()}
      />
    );
    return (
      <View style={{ backgroundColor: theme.grouped }}>
        <SwipeActions actions={swipe}>
          <View style={{ backgroundColor: theme.grouped }}>
            <RowMenu title={title} actions={actions}>{draw}</RowMenu>
          </View>
        </SwipeActions>
      </View>
    );
  };

  return <>
    <Stack.Screen options={{
      headerTitle: locked ? "Locked sessions" : "Recents",
      // A bare icon: iOS 26 sets a bar button in its own glass, and Android's top app bar keeps its actions bare. The dot
      // says a filter is on.
      headerRight: () => (
        <Pressable onPress={() => { haptic("tap"); setOptions(true); }} accessibilityRole="button"
          accessibilityLabel={filtered ? "Filters, on" : "Filters"} accessibilityHint="All or mine, by agent, and archived sessions"
          android_ripple={Platform.OS === "android" ? { color: theme.ripple, borderless: true, radius: 22 } : undefined}
          style={({ pressed }) => [styles.round, pressed && Platform.OS === "ios" && styles.pressed]}>
          <Icon name="more" size={18} color={theme.foreground} />
          {filtered ? <View pointerEvents="none" style={[styles.dot, { backgroundColor: theme.foreground, borderColor: theme.grouped }]} /> : null}
        </Pressable>
      ),
    }} />
    <SectionList
      key={scope}
      sections={sections}
      keyExtractor={(entry) => entry.key}
      contentInsetAdjustmentBehavior="automatic"
      refreshing={history.loading && history.sessions.length > 0}
      onRefresh={() => { history.refresh(); cloud.refresh(); }}
      onEndReached={() => {
        if (!history.error) history.loadMore();
        // Cloud rows mix into the list by date: its end reads the next older page of both.
        if (cloud.hasMore && !cloud.error) cloud.loadMore();
      }}
      onEndReachedThreshold={0.5}
      stickySectionHeadersEnabled={false}
      style={{ backgroundColor: theme.grouped }}
      contentContainerStyle={[styles.list, { paddingBottom: insets.bottom + 140 }]}
      ListHeaderComponent={
        <View>
          {/* What the list holds while a filter is on, with a tap that clears it. */}
          {filtered ? (
            <Pressable style={[styles.chip, { backgroundColor: theme.fill }]} onPress={() => { haptic("tap"); setScope("all"); setAgent(null); if (locked) router.setParams({ locked: "" }); }}
              accessibilityRole="button" accessibilityLabel={`Showing ${[scope === "mine" ? "your sessions" : null, locked ? "locked sessions" : null, agent].filter(Boolean).join(", ")}. Clear filters`}>
              <Text style={[styles.chipText, { color: theme.foreground }]} numberOfLines={1}>{[scope === "mine" ? "Mine" : null, locked ? "Locked" : null, agent].filter(Boolean).join(" · ")}</Text>
              <Icon name="close" size={12} color={theme.muted} />
            </Pressable>
          ) : null}
          {history.error ? <Text style={[styles.note, { color: theme.danger }]}>{history.error}</Text> : null}
          {cloud.error ? <Text style={[styles.note, { color: theme.muted }]} accessibilityLiveRegion="polite">{`${STALE} Pull down to try again.`}</Text> : null}
          {/* Trusted on Gateway, approver not confirmed here: every computer session stays locked until it is. */}
          {locked && history.approver ? (
            <Pressable style={styles.notice} onPress={() => { haptic("tap"); router.push(CONFIRM_HREF); }} accessibilityRole="button">
              <Text style={[styles.noticeAction, { color: theme.primary }]}>{CONFIRM_FIRST}</Text>
            </Pressable>
          ) : locked && history.recoveryCode ? (
            <NavRow leading={<NavIcon name="keys" />} label="Recover history" accessibilityHint="Unlocks your sessions with your recovery code"
              onPress={() => { haptic("tap"); router.push("/recover-history"); }} />
          ) : locked ? (
            <NavRow leading={<NavIcon name="keys" />} label="Recover device access"
              onPress={() => { haptic("tap"); router.push("/recover-device"); }} />
          ) : history.approver ? (
            <Pressable style={styles.notice} onPress={() => { haptic("tap"); router.push(CONFIRM_HREF); }} accessibilityRole="button"
              accessibilityLabel={`${UNCONFIRMED_TEXT} ${confirmLabel(history.approver.name)}`}>
              <Text style={[styles.noticeText, { color: theme.muted }]}>{UNCONFIRMED_TEXT}</Text>
              <Text style={[styles.noticeAction, { color: theme.primary }]}>{confirmLabel(history.approver.name)}</Text>
            </Pressable>
          ) : null}
        </View>
      }
      ListFooterComponent={history.more || cloud.hasMore ? (
        <Pressable disabled={history.loading || cloud.loadingMore} onPress={() => {
          haptic("tap");
          if (history.more) history.loadMore();
          if (cloud.hasMore) cloud.loadMore();
        }} style={styles.more} accessibilityRole="button" accessibilityLabel="Load earlier sessions">
          {history.loading || cloud.loadingMore ? <ActivityIndicator color={theme.muted} /> : <Text style={[styles.moreText, { color: theme.muted }]}>Load earlier</Text>}
        </Pressable>
      ) : undefined}
      ListEmptyComponent={history.loading ? <ActivityIndicator color={theme.muted} /> : (
        <Text style={[styles.note, { color: theme.muted }]}>
          {locked ? "No locked sessions." : agent ? `No sessions by ${agent}.` : "Your Chat, computer and cloud sessions appear here."}
        </Text>
      )}
      renderSectionHeader={({ section }) => <Text accessibilityRole="header" style={[styles.shelf, { color: theme.tertiary }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>{section.title}</Text>}
      renderItem={({ item }) => row(item)}
    />

    {/* The foot floats over the list: New session on the right, Search under it, as wide as the screen allows. */}
    <View pointerEvents="box-none" style={[styles.foot, { paddingBottom: Math.max(insets.bottom, 12) }]}>
      <PressScale hostStyle={styles.newHost} style={[styles.newButton, { backgroundColor: theme.primary }, Platform.OS === "ios" ? styles.lift : styles.raised]}
        onPress={newSession} accessibilityRole="button" accessibilityLabel="New session">
        <Icon name="plus" size={16} color={theme.onPrimary} />
        <Text style={[styles.newText, { color: theme.onPrimary }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>New session</Text>
      </PressScale>
      {/* Search in Liquid Glass on iOS, Material's raised surface on Android (`glass.tsx`). */}
      <Pressable onPress={() => { haptic("tap"); setSearching(true); }} accessibilityRole="search" accessibilityLabel="Search sessions">
        <Glass interactive style={styles.search}>
          <Icon name="search" size={18} color={theme.muted} />
          <Text style={[styles.searchText, { color: theme.muted }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>Search</Text>
        </Glass>
      </Pressable>
    </View>

    <Sheet visible={options} onClose={() => setOptions(false)}>
      <ScrollView style={{ maxHeight: height * 0.7 }}>
        <SheetTitle>Show</SheetTitle>
        <SheetRow label="All sessions" tone={scope === "all" ? "primary" : "normal"} onPress={() => choose(() => setScope("all"))} />
        <SheetRow label="Mine" tone={scope === "mine" ? "primary" : "normal"} onPress={() => choose(() => setScope("mine"))} />
        {agents.length ? <>
          <SheetTitle>Agent</SheetTitle>
          <SheetRow label="Every agent" tone={agent === null ? "primary" : "normal"} onPress={() => choose(() => setAgent(null))} />
          {agents.map(({ id, label }) => {
            const mark = AGENT_MARKS.get(id);
            return <SheetRow key={id} label={label} tone={agent === label ? "primary" : "normal"} leading={mark ? <ProviderMark model={mark} /> : undefined}
              onPress={() => choose(() => setAgent(label))} />;
          })}
        </> : null}
        <SheetTitle>More</SheetTitle>
        <SheetRow label="Archived sessions" onPress={() => { haptic("tap"); setOptions(false); router.push("/archived"); }} />
      </ScrollView>
    </Sheet>
    <ChatMenu chat={menu?.chat ?? null} start={menu?.start} onClose={() => setMenu(null)} onChanged={history.refresh} onRemoved={history.refresh}
      onError={() => { history.refresh(); toast({ text: "Couldn’t do that.", haptic: "error" }); }} />
    {cloudActions.sheets}
  </>;
}

const styles = StyleSheet.create({
  list: { paddingHorizontal: 8 },
  child: { paddingLeft: SUBSESSION_INDENT },
  shelf: { ...text.caption, fontFamily: font.regular, paddingHorizontal: 20, marginTop: 18, marginBottom: 4 },
  round: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center" },
  dot: { position: "absolute", top: 9, right: 9, width: 9, height: 9, borderRadius: 5, borderWidth: 2 },
  pressed: { opacity: 0.6 },
  chip: { flexDirection: "row", alignItems: "center", alignSelf: "flex-start", gap: 8, minHeight: 34, marginLeft: 12, marginTop: 6, paddingHorizontal: 14, borderRadius: 17 },
  chipText: { ...text.sm, fontFamily: font.medium },
  more: { alignSelf: "center", padding: 24, minHeight: 44 },
  moreText: { ...text.body, fontFamily: font.medium },
  note: { ...text.body, fontFamily: font.regular, padding: 20 },
  notice: { paddingHorizontal: 20, paddingVertical: 12, gap: 4, minHeight: 44 },
  noticeText: { ...text.secondary, fontFamily: font.regular },
  noticeAction: { ...text.secondary, fontFamily: font.medium },
  foot: { position: "absolute", left: 0, right: 0, bottom: 0, paddingHorizontal: 16, gap: 12 },
  newHost: { alignSelf: "flex-end" },
  // 44 pt, sized to its words; the plus side 4 pt tighter so it reads centred.
  newButton: { height: 44, borderRadius: 22, flexDirection: "row", alignItems: "center", gap: 6, paddingLeft: 14, paddingRight: 18 },
  newText: { ...text.secondary, fontFamily: font.medium },
  search: { height: 48, borderRadius: 24, flexDirection: "row", alignItems: "center", gap: 10, paddingHorizontal: 18, overflow: "hidden" },
  searchText: { ...text.body, fontFamily: font.regular },
  // A soft lift, so the pill floats over the rows that scroll under it; Android raises it as Material's FAB.
  lift: { shadowColor: "#000000", shadowOpacity: 0.16, shadowRadius: 12, shadowOffset: { width: 0, height: 4 } },
  raised: { elevation: 3 },
});
