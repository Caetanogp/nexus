import type { ChatSessionSummary } from "@nexus/kit";
import { Fragment, useEffect, useMemo, useRef, useState, type ComponentRef, type RefObject } from "react";
import { ActivityIndicator, Keyboard, Platform, Pressable, ScrollView, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { spokenAgo } from "@/ago";
import { useCore, useStored } from "@/auth";
import { TextInput } from "@/controls";
import { forgetTitle } from "@/code-reader";
import { confirmLabel, UNCONFIRMED_TEXT, type TitleState } from "@/code-sessions";
import { useCloudRowActions } from "@/cloud-row-menu";
import { splitCloudPins } from "@/cloud-row-actions";
import { STALE, type CloudListRow, type CloudTree } from "@/cloud-sessions";
import { drawerEntries, loudest, projectComputer, rowState, stateWord, type DrawerEntry, type DrawerGrouping, type EntryGroup } from "@/drawer-groups";
import { EMPTY_DRAWER_ORGANIZATION, moveDrawerSession, organizeDrawerSessions, type DrawerOrganization } from "@/drawer-organization";
import { DrawerSectionGhost, DrawerSectionGrip, useDrawerSectionDrag } from "@/drawer-section-drag";
import { haptic } from "@/haptics";
import { Icon } from "@/icon";
import { RowLead } from "@/drawer-row-lead";
import { NavIcon, NavRow, NavSection, SessionMark, SUBSESSION_INDENT } from "@/nav-row";
import { RowMenu, type RowAction } from "@/row-menu";
import { sessionDetail, sessionKey, sessionTitle, useHistoryTitles, type UnifiedSession } from "@/session-history";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { SwipeActions, type SwipeAction } from "@/swipe-actions";
import { visibleSessions } from "@/team-sessions";
import { useToast } from "@/toast";
import { useHiddenAuthors } from "@/use-hidden-authors";
import { useSessionPins } from "@/use-session-pins";
import { ACCESSIBILITY_FONT_SCALE } from "@/text-size";
import { font, mono, text, useTheme } from "@/theme";

/** A project shows this many sessions until Show more. */
const PROJECT_ROWS = 5;
/** A row's action that opens a sheet waits for the long-press menu to close: iOS's context menu, Android's sheet. */
const AFTER_ROW_MENU_MS = Platform.OS === "ios" ? 400 : 250;

/**
 * The drawer's sessions, grouped as the desktop's sidebar groups them (`drawer-groups.ts`): Pinned, your sections,
 * Projects (each with its place icon, its count, a tap to fold it and + for a new session there), then Recents, then
 * View all, where the filters are (`chats.tsx`). A row is what the session is (code or a chat), its title, and its mark
 * on the right while it works or needs you; VoiceOver says the state, or the age. A folded project shows its loudest
 * mark. Folds last while the app runs; the names they hold are decrypted, so they never reach the disk.
 * Cloud sessions sit in the same groups (`cloud`), and the sessions that need you come first in each.
 */
export function DrawerSessions({
  sessions,
  cloud = [],
  cloudStale,
  onRetryCloud,
  currentCloud,
  onOpenCloud,
  drawerOpen,
  drawerScroll,
  head,
  foot,
  onDragLock,
  titles: recentTitles,
  error,
  unconfirmed,
  onConfirm,
  loading,
  more,
  onRefresh,
  current,
  onOpen,
  onSeeAll,
  onLocked,
  onSyncedDeleted,
  onNewProject,
  chatActions,
}: {
  sessions: readonly UnifiedSession[];
  /** The person's cloud sessions (`cloud-store.ts`). */
  cloud?: readonly CloudListRow[];
  /** The last read of the cloud sessions failed: the rows shown are the ones read before. */
  cloudStale?: boolean;
  onRetryCloud?: () => void;
  currentCloud?: (row: CloudListRow) => boolean;
  onOpenCloud?: (row: CloudListRow) => void;
  drawerOpen: boolean;
  drawerScroll: RefObject<ComponentRef<typeof ScrollView> | null>;
  head: number;
  foot: number;
  onDragLock: (locked: boolean) => void;
  titles: Record<string, TitleState>;
  error?: string;
  /** This phone's approver is not confirmed here, so its sessions stay locked: the approver's name, or "" when unnamed. */
  unconfirmed?: string;
  onConfirm?: () => void;
  loading: boolean;
  onRefresh: () => void;
  /** The history holds more than it loaded. */
  more: boolean;
  /** The id of the session on screen. */
  current: (session: UnifiedSession) => boolean;
  onOpen: (session: UnifiedSession) => void;
  onSeeAll: () => void;
  /** Opens the list of locked sessions, from Recents' "N locked sessions" row. */
  onLocked: () => void;
  onSyncedDeleted: (id: string, title: string) => void;
  onNewProject: (computerId: string, projectName: string) => void;
  chatActions: (chat: ChatSessionSummary) => RowAction[];
}) {
  const theme = useTheme();
  const core = useCore();
  const currentCore = useRef<typeof core | null>(core);
  currentCore.current = core;
  useEffect(() => () => { if (currentCore.current === core) currentCore.current = null; }, [core]);
  const { height } = useWindowDimensions();
  const [folded, setFolded] = useState<ReadonlySet<string>>(() => new Set());
  const [opened, setOpened] = useState<ReadonlySet<string>>(() => new Set());
  // The drawer groups as the desktop's sidebar does, Projects then Recents. All sessions holds the filters (`chats.tsx`).
  const grouping: DrawerGrouping = "folder";
  const toast = useToast();
  const storage = useStored<DrawerOrganization>("choice", "session-organization");
  const [layout, setLayout] = useState(() => ({ storage, value: storage.load() ?? EMPTY_DRAWER_ORGANIZATION }));
  const organization = layout.storage === storage ? layout.value : storage.load() ?? EMPTY_DRAWER_ORGANIZATION;
  const save = (value: DrawerOrganization) => {
    storage.save(value);
    setLayout({ storage, value });
  };
  const [sectionPicker, setSectionPicker] = useState<{ core: typeof core; storage: typeof storage; session: UnifiedSession } | null>(null);
  const [sectionName, setSectionName] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<{ storage: typeof storage; session: UnifiedSession } | null>(null);
  const [deleteError, setDeleteError] = useState("");
  const deletingRef = useRef(false);
  const [deleting, setDeleting] = useState(false);
  const deleteTarget = confirmation?.storage === storage ? confirmation.session : null;
  const moving = sectionPicker?.core === core && sectionPicker.storage === storage ? sectionPicker.session : null;
  const deleteCopy = async () => {
    if (!deleteTarget || deletingRef.current) return;
    deletingRef.current = true;
    setDeleting(true);
    setDeleteError("");
    try {
      await core.deleteSyncedThread(deleteTarget.id);
      if (currentCore.current !== core) return;
      forgetTitle(core, deleteTarget.id);
      const key = sessionKey(deleteTarget);
      if (pins.keys.includes(key)) {
        if (!pins.set("synced", deleteTarget.id, false)) {
          save({ ...organization, pinned: organization.pinned.filter((id) => id !== key) });
        }
      }
      onSyncedDeleted(deleteTarget.id, sessionTitle(deleteTarget, titles));
      setConfirmation(null);
    } catch (error) {
      if (currentCore.current === core) {
        haptic("error");
        setDeleteError(error instanceof Error ? error.message : "The synced copy couldn’t be deleted.");
      }
    } finally {
      deletingRef.current = false;
      setDeleting(false);
    }
  };
  const closeSectionPicker = () => { setSectionPicker(null); setSectionName(null); };
  const move = (session: UnifiedSession, name: string | null) => {
    const key = sessionKey(session);
    const previous = organization.sections.find(({ sessions }) => sessions.includes(key))?.name ?? null;
    const next = moveDrawerSession(organization, key, name);
    save(next);
    Keyboard.dismiss();
    closeSectionPicker();
    toast({ text: name ? `Moved to ${name}` : "Moved out of section", haptic: "success", action: {
      label: "Undo", onPress: () => { if (currentCore.current === core) save(moveDrawerSession(storage.load() ?? next, key, previous)); },
    } });
  };
  const pins = useSessionPins(core, drawerOpen, organization.pinned);
  // A pinned session of a person you hid leaves the drawer too (`team-sessions.ts`).
  const { hidden } = useHiddenAuthors();
  const olderPins = useMemo(() => {
    const recentKeys = new Set(sessions.map(sessionKey));
    return visibleSessions(pins.rows, hidden).filter((row) => !recentKeys.has(sessionKey(row)));
  }, [pins.rows, sessions, hidden]);
  const pinTitles = useHistoryTitles(core, olderPins);
  const titles = { ...pinTitles, ...recentTitles };
  const pinnedKeys = new Set(pins.keys);
  const available = [...sessions, ...olderPins.filter((row) => pinnedKeys.has(sessionKey(row)))];
  const filtered = available;
  const organized = organizeDrawerSessions(filtered, { ...organization, pinned: [...pins.keys] });
  const pinnedRows = new Set(organized.pinned.map(sessionKey));
  const sections = organized.sections.filter(({ sessions }) => sessions.length);
  const targetNames = new Set(sections.map(({ name }) => name));
  const dragScope = useMemo(() => ({}), [core, storage]);
  const drag = useDrawerSectionDrag({
    scope: dragScope, enabled: drawerOpen && !moving,
    targetNames, scroll: drawerScroll, head, foot, onLock: onDragLock,
    onDrop: (key, name) => {
      const session = filtered.find((candidate) => candidate.source === "chat" && sessionKey(candidate) === key);
      if (!session || pinnedRows.has(key) || !targetNames.has(name)) return;
      move(session, name);
    },
  });
  const draggedKey = drag.dragging?.key;
  useEffect(() => {
    if (draggedKey && (!filtered.some((session) => sessionKey(session) === draggedKey) || pinnedRows.has(draggedKey))) {
      drag.cancel();
    }
  }, [draggedKey, filtered, pinnedRows, drag.cancel]);
  const cloudActions = useCloudRowActions(pins);
  const cloudPins = splitCloudPins(cloud, pins.keys);
  const groups = drawerEntries(organized.remaining, titles, grouping, cloudPins.rest);
  const toggle = (set: ReadonlySet<string>, name: string) => {
    const next = new Set(set);
    if (!next.delete(name)) next.add(name);
    return next;
  };

  const actions = (session: UnifiedSession): RowAction[] => {
    const key = sessionKey(session);
    const pinned = pins.keys.includes(key);
    const pin: RowAction = {
      key: "pin", label: pinned ? "Unpin" : "Pin",
      icon: { ios: pinned ? "pin.slash" : "pin", android: "push_pin" },
      onPress: () => {
        haptic("selection");
        if (pins.set(session.source, session.id, !pinned)) return;
        save({ ...organization, pinned: pinned ? organization.pinned.filter((id) => id !== key) : [key, ...organization.pinned] });
      },
    };
    const moveTo: RowAction = {
      key: "move", label: "Move to section", icon: { ios: "folder", android: "folder" },
      onPress: () => {
        haptic("tap");
        const selection = { core, storage, session };
        setTimeout(() => setSectionPicker(selection), AFTER_ROW_MENU_MS);
      },
    };
    const rowActions = [pin, moveTo];
    if (session.source === "chat") return [...rowActions, ...chatActions(session.chat)];
    if (!pins.userId || session.thread.personId !== pins.userId) return rowActions;
    return [...rowActions, {
      key: "delete-synced", label: "Delete synced copy", icon: { ios: "trash", android: "delete" }, destructive: true,
      onPress: () => {
        haptic("tap");
        setDeleteError("");
        const next = { storage, session };
        setTimeout(() => setConfirmation(next), AFTER_ROW_MENU_MS);
      },
    }];
  };

  const row = (session: UnifiedSession) => {
    const title = sessionTitle(session, titles);
    const key = sessionKey(session);
    const section = organization.sections.find(({ sessions }) => sessions.includes(key))?.name;
    const hasTarget = sections.some(({ name }) => name !== section);
    const canMove = session.source === "chat" && !pinnedRows.has(key) && !!organization.sections.length;
    const rowActions = actions(session);
    const selected = current(session);
    const state = rowState(session, titles);
    const word = stateWord(state);
    // The row is what the session is (code or a chat), its title, and its mark on the right while it works or needs
    // you. VoiceOver says the state, or the age at rest. Its actions open on a long press only; VoiceOver lists them as
    // the row's actions.
    const draw = (onLongPress?: () => void) => (
      <NavRow
        leading={session.source === "chat" ? <RowLead agent={null} chat /> : <RowLead agent={session.thread.agent} />}
        label={title}
        trailing={state === "idle" ? undefined : <SessionMark state={state} current={selected} />}
        selected={selected}
        onPress={() => onOpen(session)}
        onLongPress={onLongPress}
        accessibilityLabel={[title, sessionDetail(session, titles), word ?? spokenAgo(session.updatedAt)].join(", ")}
        accessibilityActions={rowActions.map(({ key, label }) => ({ name: key, label }))}
        onAccessibilityAction={({ nativeEvent }) => rowActions.find(({ key }) => key === nativeEvent.actionName)?.onPress()}
      />
    );
    return (
      <View key={key} style={[styles.rowWithActions, draggedKey === key && styles.dragSource]}>
        <View style={styles.rowBody}>
          <SwipeActions actions={rowActions.flatMap<SwipeAction>((action) => {
            if (action.key === "pin") return [{ ...action, icon: "pin", color: theme.fill, ink: theme.foreground }];
            if (action.key === "archive") return [{ ...action, icon: "archive", color: theme.fill, ink: theme.foreground }];
            return [];
          })}>
            {/* The drawer's colour on the row itself, so Pin and Archive stay hidden under it until the swipe. */}
            <View style={{ backgroundColor: theme.sidebar }}>
              <RowMenu title={title} actions={rowActions}>{draw}</RowMenu>
            </View>
          </SwipeActions>
        </View>
        {canMove ? <DrawerSectionGrip title={title} source={hasTarget ? { key, title, current: section } : undefined}
          controls={drag} onPicker={() => {
            if (draggedKey) return;
            haptic("tap");
            setSectionPicker({ core, storage, session });
          }} /> : null}
      </View>
    );
  };

  // A subsession sits under its root, one icon column in, and says what it is in place of "Cloud" (no badge, P-154).
  // Its long press and swipe are a chat row's, for a cloud session (`cloud-row-menu.tsx`).
  const cloudRow = (cloudSession: CloudListRow, child = false, children: readonly CloudListRow[] = []) => {
    const word = cloudSession.starting ? "Starting" : stateWord(cloudSession.state);
    const selected = currentCloud?.(cloudSession) ?? false;
    const rowActions = cloudActions.actions(cloudSession, children);
    const swipe = cloudActions.swipe(cloudSession, {
      pin: { color: theme.fill, ink: theme.foreground }, archive: { color: theme.fill, ink: theme.foreground },
    });
    return (
      <View key={cloudSession.key} style={[styles.rowWithActions, child && styles.child]}>
        <View style={styles.rowBody}>
          <SwipeActions actions={swipe}>
            <View style={{ backgroundColor: theme.sidebar }}>
              <RowMenu title={cloudSession.title} actions={rowActions}>{(onLongPress) => (
                <NavRow
                  leading={<RowLead agent={cloudSession.agent} />}
                  label={cloudSession.title}
                  trailing={cloudSession.state === "idle" ? undefined : <SessionMark state={cloudSession.state} current={selected} />}
                  selected={selected}
                  onPress={() => onOpenCloud?.(cloudSession)}
                  onLongPress={onLongPress}
                  accessibilityLabel={[cloudSession.title, child ? "Subsession" : "Cloud", word ?? spokenAgo(cloudSession.updatedAt)].join(", ")}
                  accessibilityActions={rowActions.map(({ key, label }) => ({ name: key, label }))}
                  onAccessibilityAction={({ nativeEvent }) => rowActions.find(({ key }) => key === nativeEvent.actionName)?.onPress()}
                />
              )}</RowMenu>
            </View>
          </SwipeActions>
        </View>
      </View>
    );
  };
  const cloudTree = ({ row: root, children }: CloudTree<CloudListRow>) =>
    <Fragment key={root.key}>{cloudRow(root, false, children)}{children.map((child) => cloudRow(child, true))}</Fragment>;
  const entry = (item: DrawerEntry) => item.kind === "session" ? row(item.session) : cloudTree({ row: item.cloud, children: item.children });
  // Pinned holds sessions and cloud sessions alike, in the pins' order.
  const pinnedSessions = new Map(organized.pinned.map((session) => [sessionKey(session), session]));
  const pinnedTrees = new Map(cloudPins.pinned.map((tree) => [tree.row.key, tree]));
  const pinned = pins.keys.flatMap((key) => {
    const session = pinnedSessions.get(key);
    if (session) return [row(session)];
    const tree = pinnedTrees.get(key);
    return tree ? [cloudTree(tree)] : [];
  });

  const project = (group: EntryGroup) => {
    const key = group.key ?? group.name;
    const isFolded = folded.has(key);
    const sessionsOf = group.entries.flatMap((item) => item.kind === "session" ? [item.session] : []);
    const computer = grouping === "folder" ? projectComputer({ name: group.name, sessions: sessionsOf }, titles) : undefined;
    const shown = opened.has(key) ? group.entries : group.entries.slice(0, PROJECT_ROWS);
    const hidden = group.entries.length - shown.length;
    const mark = isFolded ? loudest(group.entries.map((item) => item.state)) : null;
    // Where the project runs, as the desktop's place icon says it: a computer, the cloud, or a project in both or neither.
    const inCloud = group.entries.length > 0 && group.entries.every((item) => item.kind === "cloud");
    const icon = grouping === "folder" ? (computer ? "computer" : inCloud ? "globe" : "repositories") : grouping === "machine" ? "command" : "history";
    return (
      <View key={`project:${key}`}>
        <View style={styles.rowWithActions}>
          <View style={styles.rowBody}><NavRow
          leading={<NavIcon name={icon} />}
          label={<Text style={[styles.project, { color: theme.foreground }]} numberOfLines={1} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>{group.name}</Text>}
          trailing={
            <View style={styles.trailing}>
              {mark ? <SessionMark state={mark} /> : null}
              <Text style={[styles.count, { color: theme.tertiary }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>{group.entries.length}</Text>
              <View style={isFolded ? styles.chevronFolded : null}>
                <Icon name="chevron" size={13} color={theme.tertiary} />
              </View>
            </View>
          }
          onPress={() => {
            haptic("selection");
            setFolded((set) => toggle(set, key));
          }}
          accessibilityLabel={[group.name, `${group.entries.length} ${group.entries.length === 1 ? "session" : "sessions"}`, mark ? stateWord(mark) : null].filter(Boolean).join(", ")}
          accessibilityHint={isFolded ? "Shows its sessions." : "Hides its sessions."}
          accessibilityState={{ expanded: !isFolded }}
          /></View>
          {computer ? <Pressable accessibilityRole="button" accessibilityLabel={`New session in ${group.name}`}
            style={({ pressed }) => [styles.rowAction, pressed && { backgroundColor: theme.sidebarRow }]}
            onPress={() => onNewProject(computer, group.name)}>
            <Icon name="plus" size={18} color={theme.foreground} />
          </Pressable> : null}
        </View>
        {isFolded ? null : shown.map(entry)}
        {!isFolded && hidden > 0 ? (
          <NavRow leading={null} label={<Text style={[styles.more, { color: theme.muted }]}>{`Show ${hidden} more`}</Text>}
            onPress={() => { haptic("tap"); setOpened((set) => toggle(set, key)); }} />
        ) : null}
      </View>
    );
  };

  return (
    <View ref={drag.root} collapsable={false}>
      {pinned.length ? <><NavSection>Pinned</NavSection>{pinned}</> : null}
      {sections.map(({ name, sessions }) => (
        <View key={name} onLayout={({ nativeEvent }) => drag.layout(name, nativeEvent.layout)}>
          <NavSection>{name}</NavSection>
          {sessions.map(row)}
          {drag.hover === name ? <View pointerEvents="none" style={[styles.dropTarget, { borderColor: theme.primary }]} /> : null}
        </View>
      ))}
      {groups.projects.length && grouping === "folder" ? <NavSection>Projects</NavSection> : null}
      {groups.projects.map(project)}
      {(groups.recent.length || groups.locked) && grouping === "folder" ? <NavSection>Recents</NavSection> : null}
      {unconfirmed !== undefined && onConfirm ? (
        <>
          <Text style={[styles.note, { color: theme.muted }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE}>{UNCONFIRMED_TEXT}</Text>
          <NavRow leading={<NavIcon name="keys" />} label={confirmLabel(unconfirmed)} onPress={onConfirm} />
        </>
      ) : null}
      {error ? (
        <>
          <Text style={[styles.note, { color: theme.muted }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE} accessibilityLiveRegion="polite">{error}</Text>
          <NavRow leading={<NavIcon name="restore" />} label="Retry" onPress={() => { haptic("tap"); onRefresh(); }} />
        </>
      ) : loading && !sessions.length ? (
        // The rows' shape while they load, so nothing jumps when they come in.
        <View accessible accessibilityLabel="Loading sessions">
          {[0.72, 0.56, 0.64, 0.48].map((width, n) => (
            <View key={n} style={styles.ghostRow}>
              <View style={[styles.ghostIcon, { backgroundColor: theme.sidebarRow }]} />
              <View style={[styles.ghostBar, { width: `${width * 100}%`, backgroundColor: theme.sidebarRow }]} />
            </View>
          ))}
        </View>
      ) : null}
      {groups.recent.map(entry)}
      {groups.locked ? (
        <NavRow leading={<NavIcon name="lock" />} label={`${groups.locked} locked ${groups.locked === 1 ? "session" : "sessions"}`}
          accessibilityHint="Shows your locked sessions" onPress={onLocked} />
      ) : null}
      {cloudStale ? (
        <>
          <Text style={[styles.note, { color: theme.muted }]} maxFontSizeMultiplier={ACCESSIBILITY_FONT_SCALE} accessibilityLiveRegion="polite">{STALE}</Text>
          {onRetryCloud ? <NavRow leading={<NavIcon name="restore" />} label="Retry" accessibilityLabel="Retry cloud sessions" onPress={() => { haptic("tap"); onRetryCloud(); }} /> : null}
        </>
      ) : null}
      {!filtered.length && !cloud.length && !loading && !error ? <Text style={[styles.note, { color: theme.muted }]}>Your sessions show here.</Text> : null}
      {sessions.length || cloud.length ? <NavRow leading={null} label={<Text style={[styles.more, { color: theme.muted }]}>View all</Text>} accessibilityLabel="View all sessions" accessibilityHint="Filter and search every session" onPress={onSeeAll} /> : null}
      <Sheet visible={moving !== null || deleteTarget !== null} onClose={() => {
        if (deletingRef.current) return;
        setConfirmation(null);
        closeSectionPicker();
      }}>
        <ScrollView style={{ maxHeight: height * 0.6 }} keyboardShouldPersistTaps="handled">
        {moving ? sectionName === null ? <>
          <SheetTitle>Move to section</SheetTitle>
          {organization.sections.map(({ name }) => <SheetRow key={name} label={name} onPress={() => move(moving, name)} />)}
          {organization.sections.some(({ sessions }) => sessions.includes(sessionKey(moving))) ?
            <SheetRow label="Remove from section" onPress={() => move(moving, null)} /> : null}
          <SheetRow label="New section" onPress={() => { haptic("tap"); setSectionName(""); }} />
        </> : <>
          <SheetTitle>New section</SheetTitle>
          <TextInput value={sectionName} onChangeText={setSectionName} placeholder="Section name" accessibilityLabel="Section name"
            maxLength={60} returnKeyType="done" style={[styles.field, { backgroundColor: theme.fill, color: theme.foreground }]} />
          <SheetRow label="Create and move" tone={sectionName.trim() ? "primary" : "muted"} onPress={() => {
            const name = sectionName.trim();
            if (!name) return;
            const existing = organization.sections.find((section) => section.name.toLowerCase() === name.toLowerCase());
            move(moving, existing?.name ?? name);
          }} />
        </> : null}
          {deleteTarget ? <>
            <SheetTitle>{`Delete the synced copy of ${sessionTitle(deleteTarget, titles)}?`}</SheetTitle>
            <Text style={[styles.note, { color: theme.muted }]}>This permanently removes the encrypted history and keys stored in Gateway.</Text>
            {deleteError ? <Text style={[styles.note, { color: theme.danger }]} accessibilityLiveRegion="polite">{deleteError}</Text> : null}
            {deleting ? <SheetTitle>Deleting…</SheetTitle> : <>
              <SheetRow label="Delete synced copy" tone="danger" onPress={() => void deleteCopy()} />
              <SheetRow label="Cancel" onPress={() => setConfirmation(null)} />
            </>}
          </> : null}
        </ScrollView>
      </Sheet>
      {drag.dragging ? <DrawerSectionGhost title={drag.dragging.title} motion={drag.style} /> : null}
    </View>
  );
}

const styles = StyleSheet.create({
  rowWithActions: { flexDirection: "row", alignItems: "center" },
  rowBody: { flex: 1, minWidth: 0 },
  child: { paddingLeft: SUBSESSION_INDENT },
  dragSource: { opacity: 0.35 },
  dropTarget: { ...StyleSheet.absoluteFill, borderWidth: 2, borderRadius: 12 },
  rowAction: { width: 44, minHeight: 44, alignItems: "center", justifyContent: "center", borderRadius: 12 },
  field: { ...text.body, minHeight: 44, paddingHorizontal: 12, paddingVertical: 8, borderRadius: 12 },
  project: { ...text.body, fontFamily: font.medium },
  trailing: { flexDirection: "row", alignItems: "center", gap: 8 },
  count: { fontFamily: mono, fontSize: 13, lineHeight: 18, fontVariant: ["tabular-nums"] },
  // A loading row: the 44 pt row's icon and title as two quiet shapes, 12 pt in as a row's content is.
  ghostRow: { flexDirection: "row", alignItems: "center", gap: 14, minHeight: 44, paddingHorizontal: 12 },
  ghostIcon: { width: 20, height: 20, borderRadius: 6 },
  ghostBar: { height: 12, borderRadius: 6 },
  chevronFolded: { transform: [{ rotate: "-90deg" }] },
  note: { ...text.sm, fontFamily: font.regular, paddingHorizontal: 20, paddingVertical: 8 },
  more: { ...text.body, fontFamily: font.regular },
});
