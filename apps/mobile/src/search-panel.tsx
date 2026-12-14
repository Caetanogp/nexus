import { segments, type SearchGroup, type SearchResult } from "@nexus/kit";
import type { Href } from "expo-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { ActivityIndicator, KeyboardAvoidingView, Platform, Pressable, SectionList, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ago, spokenAgo } from "@/ago";
import { useCore } from "@/auth";
import { cloudHref, type CloudListRow } from "@/cloud-sessions";
import { TextInput } from "@/controls";
import { sessionDetail, sessionHref, sessionKey, sessionTitle, useSessionHistory, type UnifiedSession } from "@/session-history";
import { searchCloudRows, sessionSearchMatcher } from "@/session-search";
import type { TitleState } from "@/code-sessions";
import { rowState, stateWord } from "@/drawer-groups";
import { haptic } from "@/haptics";
import { Icon } from "@/icon";
import { NavIcon, NavLabel, NavRow, NavSection, SessionMark } from "@/nav-row";
import { ACCESSIBILITY_FONT_SCALE } from "@/text-size";
import { font, text, useTheme, type Theme } from "@/theme";

const PAUSE_MS = 250;

type Item = { kind: "recent"; session: UnifiedSession } | { kind: "result"; result: SearchResult } | { kind: "cloud"; row: CloudListRow };
type Group = { title: string; data: Item[] };

function itemKey(item: Item): string {
  if (item.kind === "recent") return `recent:${sessionKey(item.session)}`;
  if (item.kind === "cloud") return item.row.key;
  return `${item.result.type}:${item.result.id}:${item.result.messageId ?? ""}`;
}

/**
 * Search in the drawer finds sessions, and only sessions: the field at the top with Cancel, then your recent sessions
 * until you type. Typed words go to the Gateway's session search (`/v1/search?types=chats`, as Nexus UI's palette)
 * after a short pause, the previous request cancelled, and the computer sessions this phone opened match by their
 * loaded titles. Cloud sessions match the titles and projects already held by the list.
 */
export function SearchPanel({ initialQuery = "", recentSessions, recentTitles, recentError, cloudRows, onClose, onNavigate }: {
  initialQuery?: string;
  recentSessions?: UnifiedSession[];
  recentTitles?: Record<string, TitleState>;
  recentError?: string;
  cloudRows: readonly CloudListRow[];
  onClose: () => void;
  onNavigate: (href: Href) => void;
}) {
  const core = useCore();
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const history = useSessionHistory(core, 50);
  useEffect(() => { if (!recentSessions) history.refresh(); }, [core, recentSessions, history.refresh]);
  const recent = recentSessions ?? history.sessions;
  const titles = recentTitles ?? history.titles;
  const [query, setQuery] = useState(initialQuery);
  const [groups, setGroups] = useState<SearchGroup[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef<AbortController | null>(null);

  useEffect(() => {
    const q = query.trim();
    inFlight.current?.abort();
    setError(null);
    setGroups(null);
    if (!q) {
      setBusy(false);
      return;
    }
    const controller = new AbortController();
    inFlight.current = controller;
    setBusy(true);
    const timer = setTimeout(() => {
      core
        .search({ q, types: "chats", limit: 8 }, controller.signal)
        .then((r) => {
          if (controller.signal.aborted) return;
          setGroups(r.groups);
          setError(null);
        })
        .catch((e: Error) => !controller.signal.aborted && setError(e.message))
        .finally(() => !controller.signal.aborted && setBusy(false));
    }, PAUSE_MS);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [query, core]);

  const sections = useMemo<Group[]>(() => {
    const matches = sessionSearchMatcher(query);
    if (!matches) {
      return recent.length ? [{ title: "Recents", data: recent.map((session) => ({ kind: "recent", session })) }] : [];
    }
    const found = (groups ?? []).flatMap((g) => g.results).filter((result) => result.entity === "session");
    const sessions: Group = { title: "Sessions", data: found.map((result) => ({ kind: "result", result })) };
    const native: Group = {
      title: "Computer sessions · opened titles",
      data: recent.filter((s) => s.source === "synced" && titles[s.id]?.state === "open" && matches(sessionTitle(s, titles), sessionDetail(s, titles)))
        .map((session) => ({ kind: "recent", session })),
    };
    const cloud: Group = { title: "Cloud sessions", data: searchCloudRows(cloudRows, query).map((row) => ({ kind: "cloud", row })) };
    return [sessions, native, cloud].filter((s) => s.data.length > 0);
  }, [cloudRows, groups, query, recent, titles]);

  const go = (item: Item) => {
    if (item.kind === "recent") return onNavigate(sessionHref(item.session));
    if (item.kind === "cloud") return onNavigate(cloudHref(item.row));
    onNavigate({ pathname: "/session/[id]", params: { id: item.result.id } });
  };

  const empty = busy ? null : query.trim() ? `No sessions match “${query.trim()}”.` : "Search your sessions.";
  return (
    <KeyboardAvoidingView behavior={Platform.OS === "ios" ? "padding" : "height"} style={[styles.screen, { paddingTop: insets.top + 8 }]}>
      <View style={styles.head}>
        <View style={[styles.field, { backgroundColor: theme.fill }]}>
          <Icon name="search" size={16} color={theme.muted} />
          <TextInput
            style={[styles.input, { color: theme.foreground }]}
            value={query}
            onChangeText={setQuery}
            placeholder="Search sessions"
            placeholderTextColor={theme.muted}
            autoFocus
            autoCorrect={false}
            autoCapitalize="none"
            returnKeyType="search"
            clearButtonMode="while-editing"
            maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}
            accessibilityLabel="Search"
          />
          {busy ? <ActivityIndicator size="small" color={theme.muted} /> : null}
        </View>
        <Pressable onPress={() => { haptic("tap"); onClose(); }} style={({ pressed }) => [styles.cancel, { backgroundColor: theme.fill }, pressed && styles.pressed]} accessibilityRole="button" accessibilityLabel="Cancel search">
          <Icon name="close" size={17} color={theme.muted} />
        </Pressable>
      </View>
      <SectionList
        style={styles.list}
        contentContainerStyle={{ paddingBottom: insets.bottom + 16 }}
        sections={sections}
        keyExtractor={itemKey}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        stickySectionHeadersEnabled={false}
        ListHeaderComponent={<View>{error || recentError || (!recentSessions && history.error) ? <Text style={[styles.note, { color: theme.danger }]}>{error ?? recentError ?? history.error}</Text> : null}{query.trim() ? <Text style={[styles.note, { color: theme.muted }]}>Computer search covers loaded titles opened on this phone.</Text> : null}</View>}
        ListEmptyComponent={empty ? <Text style={[styles.note, styles.center, { color: theme.muted }]}>{empty}</Text> : undefined}
        renderSectionHeader={({ section }) => <NavSection>{section.title}</NavSection>}
        renderItem={({ item }) => {
          if (item.kind === "cloud") {
            const { row } = item;
            const detail = row.project ? `Cloud · ${row.project}` : "Cloud";
            return (
              <NavRow
                leading={<NavIcon name="agents" />}
                label={row.title}
                detail={detail}
                onPress={() => go(item)}
                accessibilityLabel={`${row.title}, ${detail}`}
              />
            );
          }
          return item.kind === "recent" ? (
            <NavRow leading={<SessionMark state={rowState(item.session, titles)} />} label={sessionTitle(item.session, titles)} detail={sessionDetail(item.session, titles)} meta={ago(item.session.updatedAt)} stateWord={stateWord(rowState(item.session, titles))} onPress={() => go(item)} accessibilityLabel={`${sessionTitle(item.session, titles)}, ${sessionDetail(item.session, titles)}, ${spokenAgo(item.session.updatedAt)}`} />
          ) : (
            <NavRow
              leading={<SessionMark />}
              label={
                <NavLabel>
                  <Marked text={item.result.title || "Untitled"} ranges={item.result.titleMatches} theme={theme} />
                </NavLabel>
              }
              // A session's row is its title, as the drawer's (P94·B); under it only where a message matched. Others say
              // what they are (an email, a team's path).
              detail={
                item.result.snippet ? (
                  <Marked text={item.result.snippet.text} ranges={item.result.snippet.matches} theme={theme} />
                ) : item.result.entity === "session" ? undefined : (
                  item.result.subtitle
                )
              }
              onPress={() => go(item)}
              accessibilityLabel={[item.result.title || "Untitled", item.result.snippet?.text ?? item.result.subtitle].filter(Boolean).join(", ")}
            />
          );
        }}
      />
    </KeyboardAvoidingView>
  );
}

/** Matched parts in the primary colour and medium weight (Nexus UI marks them). */
function Marked({ text: value, ranges, theme }: { text: string; ranges: [number, number][]; theme: Theme }) {
  return (
    <>
      {segments(value, ranges).map((part, n) =>
        part.match ? (
          <Text key={n} style={[styles.match, { color: theme.primary }]}>
            {part.text}
          </Text>
        ) : (
          part.text
        ),
      )}
    </>
  );
}

// The search field and Cancel have 44 pt touch targets. Its rows
// are the drawer's, 8 pt in.
const styles = StyleSheet.create({
  screen: { flex: 1 },
  head: { flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 12 },
  field: { flex: 1, flexDirection: "row", alignItems: "center", gap: 8, minHeight: 44, paddingHorizontal: 12, borderRadius: 22, borderCurve: "continuous" },
  input: { ...text.body, fontFamily: font.regular, flex: 1, paddingVertical: Platform.OS === "android" ? 6 : 9 },
  cancel: { width: 44, height: 44, alignItems: "center", justifyContent: "center", borderRadius: 22 },
  pressed: { opacity: 0.5 },
  list: { flex: 1, paddingHorizontal: 8, marginTop: 4 },
  match: { fontFamily: font.medium },
  note: { ...text.sm, fontFamily: font.regular, padding: 20 },
  center: { textAlign: "center" },
});
