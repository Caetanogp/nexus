import { originLabel } from "@nexus/kit/session-history";
import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { router, useNavigation } from "expo-router";
import { DrawerActions } from "expo-router/react-navigation";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { FlatList, Keyboard, type NativeScrollEvent, type NativeSyntheticEvent, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenKeyboardAvoidingView } from "@/screen-keyboard";
import { useCore, useStored } from "@/auth";
import { AnswerRatingFooter } from "@/answer-rating-footer";
import { answerRatingsOn, useAnswerRatings } from "@/use-answer-ratings";
import { CodeControls } from "@/code-controls";
import { useReader, useSyncedThread, useUnconfirmedApprover } from "@/code-reader";
import { agentName, costText, latestTitle, STATUS_WORDS, unreadCounts } from "@/code-sessions";
import { turnStartedAt } from "@/session-activity";
import { foldTimeline, TRANSCRIPT_VIEWS, type TimelineItem, type TranscriptView } from "@/code-timeline";
import { TimelineItemView } from "@/code-timeline-view";
import { Blank, Loading } from "@/list";
import { nameOf, useModels } from "@/models";
import { font, text, useTheme } from "@/theme";
import { NativeSessionHeader } from "@/native-session-header";
import { useComputerSession, useOptionalComputerState } from "@/computers";
import { linkStateText } from "@/computer-status";
import { useComputerLinkState } from "@/use-computer-links";
import { useCloudMachine, useServedSession } from "@/use-session-server";
import { useServerThread } from "@/use-server-thread";
import { SettingsChip } from "@/remote-settings-ui";
import { handoffPrompt } from "@/session-handoff";
import { SessionSettingsSheet, type SessionSettingsPage } from "@/session-settings-sheet";
import { useCommandModel } from "@/use-command-model";
import { composerControls } from "@/composer-controls";
import { ProviderMark } from "@/provider-mark";
import { Icon } from "@/icon";
import { haptic } from "@/haptics";
import { LAST_SESSION_PLACE, type SessionPlace } from "@/session-place";
import { terminalCommands } from "@/read-only-workbench";
import { hiddenBy } from "@/hidden-authors";
import { HiddenNotice } from "@/hidden-notice";
import { sessionReportTarget, threadHideTarget, threadKeys, type SessionAuthor } from "@/team-sessions";
import { useHiddenAuthors } from "@/use-hidden-authors";
import { EdgeFade } from "@/top-bar";

/** How close to the end still counts as at the end: new events then scroll into view. */
const FOLLOW_SLACK = 80;

/**
 * One synced coding session, read on the phone (brand v5's P57·C, "Watching"). Its last 100 events, opened
 * here, then the live stream: each new event appears as the computer syncs it, and the timeline keeps to its end while
 * you are there. "Show earlier" reads back 100 at a time. The header names it, its repository and whether it is live.
 * Phone controls send signed, encrypted commands back to the computer when its owner enabled them.
 */
export function NativeConversation({ threadId }: { threadId: string }) {
  const core = useCore();
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const navigation = useNavigation();
  const [details, setDetails] = useState<SessionSettingsPage | null>(null);
  const savedView = useStored<TranscriptView>("choice", `transcript-view:${threadId}`);
  const [transcriptView, setTranscriptView] = useState<TranscriptView>(() => TRANSCRIPT_VIEWS.find(({ id }) => id === savedView.load())?.id ?? "normal");
  const pickTranscriptView = (next: TranscriptView) => {
    haptic("selection");
    setTranscriptView(next);
    savedView.save(next);
    setDetails(null);
  };
  const models = useModels(core);
  const reader = useReader(core);
  const ready = reader.state.kind === "ready" ? reader.state : undefined;
  // Gateway's session server holds this session: it reads and steers from there, with no key and no pairing step.
  // Otherwise the sealed path, as before (an end-to-end organization, the switch off, or a session not there yet).
  const served = useServedSession(threadId);
  const serverView = useServerThread(served, threadId);
  // A cloud session: Gateway runs it and takes its send, stop and approve. No computer request reaches its machine, so
  // the computer's settings and workbench stay off; its files, changes and machine are on the cloud screen.
  const cloud = useCloudMachine(served);
  const sealedView = useSyncedThread(core, serverView ? undefined : ready, threadId);
  const view = serverView ?? sealedView;
  const identity = serverView ? served?.server.identity() : undefined;
  const steerReader = ready?.reader ?? identity;
  // The session's key, or a live link its computer accepted: either lets this phone steer it.
  const steerable = view.keyHeld === true || view.linked;
  // Trusted on Gateway, approver not confirmed here: the composer names it while the session is locked.
  const approver = useUnconfirmedApprover(ready);
  const unconfirmed = approver && !steerable ? approver.name : undefined;
  const running = view.thread?.status === "running";
  const last = useStored<SessionPlace>("place", LAST_SESSION_PLACE);
  const loaded = view.thread?.threadId;
  useEffect(() => {
    if (view.deleted || view.missing) {
      const saved = last.load();
      if (saved?.source === "synced" && saved.id === threadId) last.remove();
    } else if (loaded === threadId) {
      last.save({ id: threadId, source: "synced" });
    }
  }, [last, loaded, threadId, view.deleted, view.missing]);
  const [viewer, setViewer] = useState<{ core: typeof core; personId: string; organization?: string }>();
  useEffect(() => {
    const request = new AbortController();
    void core.me(request.signal).then(({ user, tenant }) => {
      if (!request.signal.aborted && user) setViewer({ core, personId: user.id, organization: tenant.kind === "personal" ? undefined : tenant.name });
    }, () => undefined);
    return () => request.abort();
  }, [core]);
  // The session server serves only the person's own sessions.
  const ownThread = !!serverView || (viewer?.core === core && viewer.personId === view.thread?.personId);
  // Known to be a teammate's: Report and Hide show only then, never while the viewer is still unknown.
  const viewerId = viewer?.core === core ? viewer.personId : undefined;
  const teammate = !serverView && !!viewerId && !!view.thread && view.thread.personId !== viewerId ? view.thread : undefined;
  const author = useMember(core, teammate?.personId);
  const { hidden } = useHiddenAuthors();
  const hiddenEntry = teammate ? hiddenBy(hidden, threadKeys(teammate, author)) : undefined;


  const timeline = useMemo(() => syncedTimeline(view.events), [view.events]);
  const items = useMemo(() => foldTimeline(timeline.events, running, timeline.turnEnds), [timeline, running]);
  const firstAnswer = items.find((item) => item.kind === "text" && item.answerSeq !== undefined);
  const ratings = useAnswerRatings(core, threadId, view.thread?.personId, firstAnswer?.kind === "text" ? firstAnswer.answerSeq : undefined);
  const images = useMemo(() => new Map(timeline.images.map((image) => [image.id, image])), [timeline.images]);
  const terminal = useMemo(() => terminalCommands(timeline.events), [timeline.events]);
  const title = latestTitle(view.events);
  const unread = unreadCounts(view.events);
  const computerId = view.computerId ?? "";
  const remote = useComputerSession(cloud ? "" : computerId, threadId);
  // The computer's device link: asleep, or why it can't be reached, said where the composer's status goes.
  const link = useComputerLinkState(computerId || undefined);
  const linkNote = link && (link.kind === "asleep" || link.kind === "error") ? linkStateText(link, title?.origin?.kind === "computer" ? title.origin.name : "this computer") : undefined;
  const settingsState = useOptionalComputerState(remote.session);
  useEffect(() => { remote.session?.observeModel(view.thread?.model); }, [remote.session, view.thread?.model]);
  const described = useRef<object | undefined>(undefined);
  useEffect(() => {
    if (!details || details === "changes" || details === "terminal") { described.current = undefined; return; }
    if (details === "transcript") return;
    if (!remote.session || !settingsState.loaded || described.current === remote.session) return;
    described.current = remote.session;
    void remote.session.describe();
  }, [details, remote.session, settingsState.loaded]);
  const openHandoffSession = useCallback((id: string) => {
    setDetails(null);
    router.push({ pathname: "/session/[id]", params: { id, source: "synced" } });
  }, []);
  useEffect(() => {
    const created = settingsState.created;
    if (!created?.ready) return;
    remote.session?.opened();
    openHandoffSession(created.threadId);
  }, [settingsState.created, remote.session, openHandoffSession]);
  const handoff = useMemo(() => ready && view.thread && !view.deleted && !view.missing && computerId && settingsState.settings
    ? { prompt: details === "handoff" ? handoffPrompt(items) : "", onOpen: openHandoffSession } : undefined,
  [ready, view.thread, view.deleted, view.missing, computerId, settingsState.settings, details, items, openHandoffSession]);
  const model = useCallback((id: string) => nameOf(models, id), [models]);
  // The computer's settings refused this session (a run in a terminal): its model changes by command instead.
  const refused = !settingsState.settings && !!(settingsState.error ?? remote.error);
  const commandModel = useCommandModel({ core, threadId, reader: steerReader, computerId, agent: view.thread?.agent ?? null,
    current: view.thread?.model ?? null, enabled: !!details && ownThread && steerable && !!computerId && refused });

  // The composer floats over the transcript's foot, as in Chat: the transcript scrolls under it and ends above it.
  const [dock, setDock] = useState(() => ONE_LINE_DOCK + Math.max(insets.bottom, 12));

  // Keep to the end while the reader is there; leave them where they are once they scroll up.
  const list = useRef<FlatList<TimelineItem>>(null);
  const atEnd = useRef(true);
  const onScroll = (event: NativeSyntheticEvent<NativeScrollEvent>) => {
    const { contentOffset, contentSize, layoutMeasurement } = event.nativeEvent;
    atEnd.current = contentOffset.y + layoutMeasurement.height >= contentSize.height - FOLLOW_SLACK;
  };
  const first = useRef(true);
  const onContentSizeChange = () => {
    if (!atEnd.current) return;
    list.current?.scrollToEnd({ animated: !first.current });
    if (items.length) first.current = false;
  };

  const state = !view.thread ? null : running && view.live === "live" ? "Live" : running && view.live === "reconnecting" ? "Reconnecting…" : view.thread.status ? STATUS_WORDS[view.thread.status] : null;
  const origin = originLabel(title?.origin ?? { kind: "unknown" });
  const agentLine = [agentName(view.thread?.agent ?? null), view.thread?.model ? model(view.thread.model) : null].filter(Boolean).join(" · ") || null;
  // A hidden person's session shows none of its words, its title included.
  const shownTitle = (!hiddenEntry && title?.title) || "Session";
  const header = <NativeSessionHeader title={shownTitle} origin={origin} agent={agentLine} status={state} cost={costText(view.thread?.totals.costUsd)}
    onSidebar={() => navigation.dispatch(DrawerActions.openDrawer())} onDetails={() => setDetails("summary")} />;
  const startedAt = turnStartedAt(view.events);
  const settings = <SessionSettingsSheet page={details} onPage={setDetails} onClose={() => setDetails(null)} session={remote.session} state={settingsState} error={remote.error}
    title={shownTitle} origin={origin} project={hiddenEntry ? undefined : title?.projectName} agent={agentName(view.thread?.agent ?? null)}
    transcriptView={transcriptView} onTranscriptView={pickTranscriptView}
    workbench={!!computerId && !cloud && view.keyHeld === true} terminal={terminal} running={running} handoff={handoff} command={commandModel}
    report={teammate ? { target: sessionReportTarget(teammate, title?.title, author, viewer?.organization), hide: threadHideTarget(teammate, viewerId, author) } : undefined} />;
  const selectedModel = settingsState.settings?.models.find((m) => m.id === settingsState.settings?.model)?.name ?? settingsState.settings?.model ?? view.thread?.model ?? "Model";
  const payer = settingsState.settings?.payer;
  const payerText = payer?.kind === "plan" ? "Plan" : payer?.kind === "apiKey" ? "API key" : payer?.kind === "gateway" ? "Nexus" : "Who pays";
  const openSettings = (page: SessionSettingsPage) => { Keyboard.dismiss(); setDetails(page); };
  const composerSettings = <>
    <Pressable onPress={() => openSettings("summary")} style={composerControls.target} accessibilityRole="button" accessibilityLabel="Session settings"><Icon name="more" size={18} color={theme.muted} /></Pressable>
    {cloud ? null : <>
    <SettingsChip label="Model" value={selectedModel} leading={<ProviderMark model={settingsState.settings?.model ?? view.thread?.model ?? "nexus"} size={14} />} onPress={() => openSettings("model")} />
    <SettingsChip label="Who pays" value={payer?.label ?? "Who pays"} displayValue={payerText} leading={<Icon name="members" size={14} color={theme.muted} />} onPress={() => openSettings("payer")} />
    </>}
  </>;
  const gate = (body: React.ReactNode) => <View style={styles.screen}>{header}<View style={styles.screen}>{body}</View>{settings}</View>;

  const s = reader.state;
  const connect = { label: "Connect phone", onPress: () => router.push("/connect") };
  if (!serverView && s.kind === "error") return gate(<Blank title="Couldn't load your devices" body={s.message} tone="danger" action={{ label: "Retry", onPress: reader.refresh }} />);
  if (!serverView && s.kind !== "loading" && s.kind !== "ready" && s.kind !== "error") return gate(<Blank title="This phone can't read your sessions yet" body={PAIRING_WORDS[s.kind]} action={connect} />);
  if (view.deleted) return gate(<Blank title="This session was deleted" body="Nothing of it is kept on this phone." />);
  if (view.missing) return gate(<Blank title="This session isn't here" body="It was deleted, or it belongs to another organization." />);
  if (view.error && !view.thread) return gate(<Blank title="Couldn't load this session" body={view.error} tone="danger" action={{ label: "Retry", onPress: view.retry }} />);
  if (!view.thread) return gate(<Loading alone rows={5} />);
  if (hiddenEntry) return gate(<HiddenNotice entry={hiddenEntry} />);

  // An unconfirmed approver is why no event opens: the composer says so, so these notes do not guess another reason.
  const notes = unconfirmed !== undefined ? [] : [
    unread.noKey ? `${unread.noKey} ${unread.noKey === 1 ? "event" : "events"} this phone holds no key for: they were synced before it was paired.` : null,
    unread.local ? `${unread.local} ${unread.local === 1 ? "event stays" : "events stay"} on the computer, by your organization's policy.` : null,
    unread.unreadable ? `${unread.unreadable} ${unread.unreadable === 1 ? "event" : "events"} didn't open on this phone.` : null,
  ].filter((note): note is string => !!note);

  return (
    <ScreenKeyboardAvoidingView style={styles.screen} keyboardVerticalOffset={0}>
      {header}
      {/* The page above the keyboard: the padding the keyboard adds shrinks it, which carries the floating dock up. */}
      <View style={[styles.screen, { backgroundColor: theme.screen }]}>
        <FlatList
          ref={list}
          style={styles.screen}
          contentContainerStyle={[styles.content, { paddingBottom: steerReader ? dock + 8 : 24 }]}
          scrollIndicatorInsets={{ bottom: steerReader ? dock : 0 }}
          keyboardDismissMode="interactive"
          data={items}
          keyExtractor={(item) => item.key}
          renderItem={({ item }) => {
            const timeline = <TimelineItemView item={item} images={images} model={model} view={transcriptView} outputActions={ownThread} />;
            if (!answerRatingsOn || item.kind !== "text" || item.answerSeq === undefined) return timeline;
            const seq = item.answerSeq;
            return <View>
              {timeline}
              <AnswerRatingFooter answer={item.text}
                audience={ratings.snapshot?.audience}
                saved={ratings.snapshot?.ratings.find((rating) => rating.answerSeq === seq)}
                pending={ratings.snapshot?.pending.find((rating) => rating.answerSeq === seq)?.value.rating}
                failed={ratings.failedAnswer === seq}
                onRating={(value) => ratings.put(seq, value)} />
            </View>;
          }}
          onScroll={onScroll}
          scrollEventThrottle={64}
          onContentSizeChange={onContentSizeChange}
          maintainVisibleContentPosition={{ minIndexForVisible: 0 }}
          ListHeaderComponent={
            <View style={styles.head}>
              {cloud ? (
                <Pressable onPress={() => router.push({ pathname: "/cloud-sessions/[id]", params: { id: threadId, manage: "1" } })} style={[styles.earlier, { backgroundColor: theme.fill }]} accessibilityRole="button" hitSlop={6}>
                  <Text style={[styles.earlierText, { color: theme.foreground }]}>Files, changes and machine</Text>
                </Pressable>
              ) : null}
              {view.more ? (
                <Pressable onPress={view.loadOlder} disabled={view.loadingOlder} style={[styles.earlier, { backgroundColor: theme.fill }]} accessibilityRole="button" hitSlop={6}>
                  <Text style={[styles.earlierText, { color: theme.foreground }]}>{view.loadingOlder ? "Loading…" : "Show earlier"}</Text>
                </Pressable>
              ) : null}
              {notes.map((note) => (
                <Text key={note} style={[styles.note, { color: theme.tertiary }]}>
                  {note}
                </Text>
              ))}
            </View>
          }
          ListEmptyComponent={<Text style={[styles.note, { color: theme.tertiary }]}>Nothing to show yet. It appears here as the session runs.</Text>}
          keyboardShouldPersistTaps="handled"
        />
      {steerReader ? (
        <View style={styles.dock} pointerEvents="box-none" onLayout={(e) => setDock(e.nativeEvent.layout.height)}>
          {/* The activity and receipt lines sit over the transcript too: the screen fades in behind the whole dock. */}
          <EdgeFade color={theme.screen} edge="bottom" style={[StyleSheet.absoluteFill, { top: -20 }]} />
          <CodeControls key={threadId} core={core} threadId={threadId} computerId={computerId || undefined} linkNote={linkNote} reader={steerReader} events={timeline.events} running={running}
            unlocked={steerable} checkingKey={view.keyHeld === undefined && !view.linked} unconfirmed={unconfirmed} bottom={insets.bottom} settings={composerSettings} startedAt={startedAt} />
        </View>
      ) : null}
      </View>
      {settings}
    </ScreenKeyboardAvoidingView>
  );
}

/** A teammate as the organization's member list names them; `undefined` until read, or when the list is refused. */
function useMember(core: ReturnType<typeof useCore>, personId: string | undefined): SessionAuthor | undefined {
  const [found, setFound] = useState<{ core: typeof core; member: SessionAuthor }>();
  useEffect(() => {
    if (!personId) return;
    let live = true;
    core.members().then(({ members }) => {
      const member = members.find((m) => m.userId === personId);
      if (live && member) setFound({ core, member });
    }, () => undefined);
    return () => { live = false; };
  }, [core, personId]);
  return found?.core === core && found.member.userId === personId ? found.member : undefined;
}

/** What an unpaired, pending, expired or revoked phone does next. */
const PAIRING_WORDS = {
  unpaired: "Connect this phone to a computer that runs Nexus.",
  pending: "Approve this phone on your computer, or connect it again.",
  expired: "This phone's approval expired. Connect it again.",
  revoked: "This phone was removed from your devices. Connect it again.",
} as const;

/** A one-line composer's height above the home indicator, before the dock measures itself: pill and its padding. */
const ONE_LINE_DOCK = 96;

const styles = StyleSheet.create({
  screen: { flex: 1 },
  dock: { position: "absolute", left: 0, right: 0, bottom: 0 },
  content: { paddingHorizontal: 16, paddingTop: 16, gap: 14 },
  head: { gap: 8, alignItems: "center" },
  earlier: { minHeight: 44, paddingHorizontal: 16, borderRadius: 18, justifyContent: "center", marginBottom: 6 },
  earlierText: { ...text.sm, fontFamily: font.medium },
  note: { ...text.caption, fontFamily: font.regular, textAlign: "center" },
});
