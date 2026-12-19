import type { CodeAction } from "@nexus/kit";
import { cloudEventsToOpened } from "@nexus/kit/cloud-session-helpers";
import { pendingCodeApprovals } from "@nexus/kit/remote-control";
import { syncedTimeline } from "@nexus/kit/synced-timeline";
import { router, Stack, useLocalSearchParams, useNavigation } from "expo-router";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { FlatList, Keyboard, ScrollView, StyleSheet, Text, View } from "react-native";
import { useAuth, useCore, useStored } from "@/auth";
import { CloudAttachButton, CloudAttachmentTray, useCloudAttachments } from "@/cloud-attachment-controls";
import { cloudRelayFiles } from "@/cloud-attachments";
import { agreeToCloudSend } from "@/cloud-consent";
import { CloudDesktopRow } from "@/cloud-desktop-row";
import { cloudEnd } from "@/cloud-end";
import { cloudError, cloudSleepDetail, cloudStatusWord, steerRoute, stillWaking, turnOpen, WAKING } from "@/cloud-sessions";
import { CloudSessionFileSection } from "@/cloud-session-file-section";
import { CloudSessionHeader } from "@/cloud-session-header";
import { CloudSessionMenu, CloudSessionMenuButton, type CloudSessionMenuStep, type EndAction } from "@/cloud-session-menu";
import { cloudStartFiles } from "@/cloud-start-files";
import { forgetCloudRow, useCloud } from "@/cloud-store";
import { CloudTaskSheet } from "@/cloud-task-sheet";
import { CodeApprovalCard } from "@/code-controls";
import { foldTimeline, TRANSCRIPT_VIEWS, type TranscriptView } from "@/code-timeline";
import { TimelineItemView } from "@/code-timeline-view";
import { ComposerSend, composerControls, INPUT_PAD } from "@/composer-controls";
import { linesOf } from "@/composer-text";
import { clientIdentity } from "@/connection-intent";
import { keptConsent, useConsentQuestion } from "@/consent-sheet";
import { TextInput } from "@/controls";
import { Composer } from "@/conversation-composer";
import { haptic } from "@/haptics";
import { Blank, Busy, Footnote, Loading, Page, Row, Section } from "@/list";
import { nameOf, useModels } from "@/models";
import { SessionMark } from "@/nav-row";
import { useOrgs } from "@/org-switcher";
import { orgLabel } from "@/orgs";
import { RemoteChoice } from "@/remote-settings-ui";
import { ScreenKeyboardAvoidingView } from "@/screen-keyboard";
import { Segmented } from "@/segmented";
import { activityText, turnStartedAt } from "@/session-activity";
import { hasOutput, sessionTab, type SessionTab } from "@/session-output";
import { sessionElsewhere } from "@/session-elsewhere";
import { SessionOutputSummary } from "@/session-output-summary";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { font, text, useTheme } from "@/theme";
import { useToast } from "@/toast";
import { useCloudPull } from "@/use-cloud-pull";
import { useCloudSession } from "@/use-cloud-session";
import { useCloudSessionFiles } from "@/use-cloud-session-files";
import { useCloudSteer } from "@/use-cloud-steer";
import { useCloudTasks } from "@/use-cloud-tasks";
import { useNow } from "@/use-now";
import { sessionHref } from "@/session-history";
import { useServedCloudSession } from "@/use-session-server";
import { usePushAsk } from "@/use-push";
import { useEarlierForSummary, useSessionOutput } from "@/use-session-output";
import { useSwitchOrg } from "@/use-switch-org";

const TABS: { id: SessionTab; label: string }[] = [{ id: "summary", label: "Summary" }, { id: "transcript", label: "Transcript" }];
const noDelivery = () => undefined;
const noSubscription = () => () => undefined;

/**
 * A cloud session on the phone: its live transcript, the agent's requests above the composer, and the composer,
 * always there. Send, Allow or Deny, and Stop go to the session (`cloud-steer.ts`). `id` is a
 * session Gateway started (`cs_…`) or a desktop session's machine (`cm_…`, with `thread`). `ask` (from a push) opens the
 * waiting requests as a sheet.
 *
 * When Gateway's session server serves the session, it opens on the served screen (`/session/[id]`), read and steered
 * as a computer's session is; this screen is then only for its files, changes and machine (`manage`). Otherwise (an
 * end-to-end organization, the server or Remote control off) this screen reads and steers it, as before.
 */
export default function CloudSession() {
  const { id, thread, ask, manage } = useLocalSearchParams<{ id: string; thread?: string; ask?: string; manage?: string }>();
  const core = useCore();
  const kept = manage === "1";
  // A `cm_…` id names a machine: its session's id is known once the cloud list read it (`CloudTranscript`).
  const served = useServedCloudSession(kept || thread ? undefined : id);
  useEffect(() => { if (served) router.replace(sessionHref({ id, source: "synced" })); }, [served, id]);
  if (served) return <Loading alone />;
  return <CloudTranscript key={`${clientIdentity(core)}:${id}:${thread ?? ""}`} id={id} thread={thread} ask={ask === "1"} kept={kept} />;
}

function CloudTranscript({ id, thread, ask, kept }: { id: string; thread?: string; ask: boolean; kept: boolean }) {
  const core = useCore();
  const navigation = useNavigation();
  const toast = useToast();
  const theme = useTheme();
  const models = useModels(core);
  const view = useCloudSession(core, id, thread);
  const servedId = view.row?.sessionId ?? undefined;
  const served = useServedCloudSession(kept || !thread ? undefined : servedId);
  useEffect(() => { if (served && servedId) router.replace(sessionHref({ id: servedId, source: "synced" })); }, [served, servedId]);
  const steer = useCloudSteer(core, `${id}:${thread ?? ""}`);
  const { refresh: refreshCloud } = useCloud(core, false);
  const flow = cloudEnd(core);
  usePushAsk();
  const [showTranscriptViews, setShowTranscriptViews] = useState(false);
  const savedView = useStored<TranscriptView>("choice", `cloud-transcript-view:${id}`);
  const [transcriptView, setTranscriptView] = useState(() => {
    const saved = savedView.load();
    return TRANSCRIPT_VIEWS.find(({ id }) => id === saved) ?? TRANSCRIPT_VIEWS[0];
  });
  const row = view.row;
  const start = cloudStartFiles(core, row?.sessionId ?? id);
  const snapshot = start?.snapshot ?? noDelivery;
  const delivery = useSyncExternalStore(start?.subscribe ?? noSubscription, snapshot, snapshot);
  const startPending = delivery?.kind === "waiting" || delivery?.kind === "sending";
  const sleepDetail = row?.asleep ? cloudSleepDetail(row.sleptBecause) : null;
  const sendBlockedReason = sleepDetail?.blocksSend ? sleepDetail.text : undefined;
  const title = view.session?.title?.trim() || row?.title || "Cloud session";
  const converted = useMemo(() => cloudEventsToOpened(view.page?.events ?? [], {
    threadId: view.page?.threadId, title, repo: view.session?.repo,
  }), [view.page, title, view.session?.repo]);
  const timeline = useMemo(() => syncedTimeline(converted.opened), [converted]);
  const working = !!row?.live && (view.session?.state === "starting" || turnOpen(timeline.events));
  const inProgress = !!row?.starting || working;
  const items = useMemo(() => foldTimeline(timeline.events, working), [timeline, working]);
  const images = useMemo(() => new Map(timeline.images.map((image) => [image.id, image])), [timeline]);
  const [answered, setAnswered] = useState<ReadonlySet<string>>(new Set());
  const approvals = useMemo(() => pendingCodeApprovals(timeline.events).filter((approval) => !answered.has(approval.requestId)), [timeline, answered]);
  const startedAt = turnStartedAt(converted.opened);
  const now = useNow(working && !approvals.length);
  // What it made (the Summary): a finished or paused session opens on it; one whose machine is starting, or that works
  // or waits on you, opens on the transcript, and goes back to it when the agent starts again.
  const made = useSessionOutput({ core, timeline, running: inProgress || approvals.length > 0, machineId: row?.machineId, history: converted });
  const cloudFiles = useCloudSessionFiles(core, row?.sessionId, made.atRest);
  const { pull } = useCloudPull(core, row);
  const output = { ...made.output, pr: made.output.pr ?? pull ?? null };
  // A long session's latest page may hold neither its pull request nor its last edit: the Summary reads further back.
  useEarlierForSummary(made, { more: view.more, loadingEarlier: view.loadingEarlier, loadEarlier: view.loadEarlier, first: view.page?.events[0]?.seq });
  const [picked, setPicked] = useState<SessionTab | null>(null);
  useEffect(() => { if (inProgress) setPicked((current) => current === "transcript" ? null : current); }, [inProgress]);
  const hostMachine = view.session?.machine ?? view.machine;
  const summaryHasOutput = made.atRest && (hasOutput(output) || cloudFiles.files.length > 0);
  const tab = sessionTab(summaryHasOutput || !!hostMachine, picked ?? (summaryHasOutput ? null : "transcript"));
  const onSummary = tab === "summary";
  const tasks = useCloudTasks({
    steer, target: row, visible: !onSummary, pollCount: view.pollCount, history: converted.opened,
    online: hostMachine?.hostOnline === true, refresh: view.refresh,
  });

  const [draft, setDraft] = useState("");
  const attachments = useCloudAttachments();
  const hasFiles = attachments.items.length > 0;
  const [lines, setLines] = useState(1);
  const [focused, setFocused] = useState(false);
  const [busy, setBusy] = useState<"send" | "stop" | "approve" | "sleep" | "end">();
  const acting = useRef(false);
  const [menu, setMenu] = useState<CloudSessionMenuStep | null>(null);
  const [slept, setSlept] = useState(false);
  const [note, setNote] = useState<{ text: string; tone: "muted" | "danger" }>();
  const [askSheet, setAskSheet] = useState(ask);
  const [endSheet, setEndSheet] = useState(false);
  // Sheet keeps its rows mounted while it closes. Clear their permission to end the session immediately.
  const endSheetOpen = useRef(false);
  const showEndSheet = (open: boolean) => {
    endSheetOpen.current = open;
    setEndSheet(open);
  };
  // Gateway holds the input until the host is online.
  const [queued, setQueued] = useState(false);
  const waking = queued && !sendBlockedReason && stillWaking(hostMachine);
  useEffect(() => { if (queued && !stillWaking(hostMachine)) setQueued(false); }, [queued, hostMachine]);
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const consent = useConsentQuestion(core);
  const asking = useRef(false);

  const act = async (kind: NonNullable<typeof busy>, work: () => Promise<string | null | undefined>) => {
    if (acting.current || !mounted.current || !row) return;
    acting.current = true;
    setBusy(kind);
    setNote(undefined);
    try {
      const done = await work();
      if (!mounted.current || done === undefined) return;
      haptic("success");
      if (done) setNote({ text: done, tone: "muted" });
      if (kind !== "end" || navigation.isFocused()) view.refresh();
    } catch (error) {
      if (mounted.current) { haptic("error"); setNote({ text: cloudError(error, "session"), tone: "danger" }); }
    } finally {
      acting.current = false;
      if (mounted.current) setBusy(undefined);
    }
  };
  const send = async () => {
    const message = draft.trim();
    if ((!message && !hasFiles) || !row || sendBlockedReason || startPending || attachments.preparing || busy || asking.current) return;
    Keyboard.dismiss();
    // App Review 5.1.2(i): the message and files go to the session model's provider. A decline keeps the draft.
    asking.current = true;
    const allowed = await agreeToCloudSend(view.session?.model, models, keptConsent, consent.ask).catch(() => false)
      .finally(() => { asking.current = false; });
    if (!allowed || !mounted.current) return;
    const files = cloudRelayFiles(attachments.items);
    haptic("send");
    const waitsForHost = (row.asleep || !!row.starting) && steerRoute("send", row, hasFiles) === "gateway";
    void act("send", async () => {
      await steer.send(row, message, working, files);
      if (mounted.current) {
        setDraft((current) => current.trim() === message ? "" : current);
        attachments.clear();
        if (waitsForHost) setQueued(true);
      }
      return working ? "Sent. It runs after the current step." : null;
    });
  };
  const stop = (retry: boolean) => {
    if (!row || (retry && !endSheetOpen.current)) return;
    Keyboard.dismiss();
    haptic("tap");
    void act("stop", async () => {
      const result = await steer.stop(row).catch((error: unknown) => {
        if (mounted.current) showEndSheet(false);
        throw error;
      });
      if (!mounted.current) return;
      if (result === "unreachable") {
        if (!retry) showEndSheet(true);
        return;
      }
      showEndSheet(false);
      return "Stopped. Everything so far is kept; your next message continues the session.";
    });
  };
  const end = () => {
    const sessionId = row?.sessionId;
    if (!endSheetOpen.current || !sessionId) return;
    void act("stop", async () => {
      showEndSheet(false);
      await steer.end(sessionId);
      return "Stopped. This session ended; everything it did is kept.";
    });
  };
  const answer = (action: CodeAction) => {
    if (action.kind !== "approve" || !row) return;
    haptic("send");
    const approval = { requestId: action.requestId, decision: action.decision, message: action.message, answers: action.answers };
    const asleep = row.asleep && steerRoute("approve", row, approval) === "gateway";
    void act("approve", async () => {
      await steer.approve(row, approval);
      if (mounted.current) setAnswered((current) => new Set([...current, action.requestId]));
      if (asleep && mounted.current) setQueued(true);
      return null;
    });
  };

  const startNote = delivery?.kind === "waiting" ? "Your files go in once the machine is up."
    : delivery?.kind === "sending" ? "Sending your files…"
    : delivery?.kind === "failed" ? delivery.message : undefined;
  const startNotice = startNote ? <>
    <Text style={[styles.note, { color: delivery?.kind === "failed" ? theme.danger : theme.muted }]}
      accessibilityLiveRegion="polite">{startNote}</Text>
    {delivery?.kind === "failed" ? <Row label="Retry sending files" disabled={!!busy} onPress={start?.retry} /> : null}
  </> : null;
  if (!row) return <>
    <Stack.Screen options={{ title: "Cloud session" }} />
    {view.missing ? <NotHere /> : view.error ? <Blank title="Couldn’t open this session" body={view.error} action={{ label: "Retry", onPress: view.refresh }} /> : <Loading alone />}
    {startNotice}
  </>;

  const target = hostMachine ? { machineId: hostMachine.id, machineState: hostMachine.state, sessionId: row.sessionId } : null;
  const canSleep = hostMachine?.state === "ready" && !row.asleep;
  const sleep = () => {
    if (!target || !canSleep) return;
    void act("sleep", async () => {
      setMenu(null);
      const machine = await flow.sleep(target);
      refreshCloud();
      if (mounted.current) {
        steer.close();
        view.applySleep(machine);
        setQueued(false);
        setSlept(true);
      }
      return null;
    });
  };
  const archiveOrDelete = (action: EndAction, force: boolean) => {
    if (!target || (force && (menu?.kind !== "warning" || menu.machineId !== target.machineId || menu.action !== action))) return;
    void act("end", async () => {
      setMenu(null);
      const result = await flow.end(target, { force });
      if (result.kind !== "ended") {
        const worktrees = result.kind === "unpushed" ? result.worktrees : [];
        if (mounted.current && navigation.isFocused()) setMenu({ kind: "warning", action, machineId: target.machineId, worktrees });
      } else {
        forgetCloudRow(core, row.key, row.sessionId);
        if (mounted.current && navigation.isFocused()) {
          toast({ text: `${action === "archive" ? "Archived" : "Deleted"} “${title}”`, haptic: false });
          router.back();
        }
      }
      return null;
    });
  };

  const status = slept && row.asleep && !row.failed && !row.starting && !waking
    ? "Asleep"
    : cloudStatusWord(row, { asks: approvals.length, working, waking, stopped: view.session?.state === "stopped" });
  const activity = row.starting ? status : activityText({ running: working, waiting: approvals.length > 0, since: startedAt, now });
  const place = ["Cloud", row.project].filter(Boolean).join(" · ");
  const hasDraft = !!draft.trim() || hasFiles;
  const stopping = working && !hasDraft && !attachments.preparing;
  const cards = (list: typeof approvals) => list.map((approval) => (
    <CodeApprovalCard key={approval.requestId} approval={approval} disabled={!!busy} onSubmit={answer} />
  ));

  return <ScreenKeyboardAvoidingView behavior="padding" style={[styles.screen, { backgroundColor: theme.screen }]}>
    <Stack.Screen options={{
      title,
      headerRight: target ? () => <CloudSessionMenuButton disabled={!!busy} loading={busy === "sleep" || busy === "end"} onPress={() => {
        Keyboard.dismiss();
        haptic("tap");
        setMenu({ kind: "menu" });
      }} /> : undefined,
    }} />
    <FlatList data={onSummary ? [] : items} keyExtractor={(item) => item.key} keyboardShouldPersistTaps="handled"
      contentContainerStyle={styles.transcript} onRefresh={() => { view.refresh(); cloudFiles.refresh(); }} refreshing={false}
      ListHeaderComponent={<View style={styles.head}>
        <CloudSessionHeader place={place} status={status} problem={view.session?.error || view.error || view.historyError || undefined}>
          {sleepDetail ? <Footnote>{sleepDetail.text}</Footnote> : null}
          {tab ? <Segmented label="Show" options={TABS} value={tab} onChange={setPicked} /> : null}
          {onSummary ? <SessionOutputSummary {...made} output={output} onAsk={(words) => { haptic("tap"); setDraft(words); }}
            onChanges={row.machineId && row.threadId ? () => {
              haptic("tap");
              router.push({ pathname: "/cloud-sessions/[id]/changes", params: { id, thread: row.threadId, ...(output.pr ? { hasPull: "1" } : {}) } });
            } : undefined}
            desktop={hostMachine ? <CloudDesktopRow key={hostMachine.id} core={core} machine={hostMachine} onWatch={() => setPicked("summary")} /> : undefined}
            files={row.sessionId && cloudFiles.files.length ? <CloudSessionFileSection core={core} sessionId={row.sessionId} files={cloudFiles.files} /> : undefined}
          /> : null}
        </CloudSessionHeader>
        {onSummary ? null : <>
          <Row label="Transcript view" value={transcriptView.label} chevron onPress={() => {
            Keyboard.dismiss();
            haptic("tap");
            setShowTranscriptViews(true);
          }} />
          {tasks.tasks.length ? <Row label="Tasks" value={String(tasks.tasks.length)} chevron
            onPress={() => tasks.show({ kind: "list" })} /> : null}
          {!tasks.tasks.length && tasks.listError ? <Footnote tone="danger">{tasks.listError}</Footnote> : null}
          {view.more ? <Row label={view.loadingEarlier ? "Loading earlier events…" : "Show earlier events"}
            disabled={view.loadingEarlier} onPress={() => void view.loadEarlier()} /> : null}
          {converted.omitted || converted.unreadable ? <Footnote>{converted.omitted + converted.unreadable} events are unavailable.</Footnote> : null}
        </>}
      </View>}
      ListEmptyComponent={onSummary ? undefined : <Footnote>{view.page?.enabled === false ? "Cloud history storage is off for this organization." : "Transcript events will appear here."}</Footnote>}
      renderItem={({ item }) => <TimelineItemView item={item} images={images} model={(model) => nameOf(models, model)} view={transcriptView.id} taskOutput={tasks.taskOutput} />}
    />
    <View style={styles.dock}>
      {approvals.length ? <ScrollView style={styles.approvals} contentContainerStyle={styles.approvalList} keyboardShouldPersistTaps="handled">
        {approvals.length > 1 ? <Text style={[styles.count, { color: theme.muted }]}>{`${approvals.length} asks`}</Text> : null}
        {cards(approvals)}
      </ScrollView> : null}
      {activity ? <View style={styles.activity} accessible accessibilityLabel={activity} accessibilityLiveRegion="polite">
        <SessionMark state={!row.starting && approvals.length ? "needsYou" : "working"} />
        <Text style={[styles.activityText, { color: theme.muted }]} numberOfLines={row.starting ? undefined : 1}>{activity}</Text>
      </View> : null}
      {waking && !note ? <Text style={[styles.note, { color: theme.muted }]} accessibilityLiveRegion="polite" testID="cloud-session-waking">{WAKING}</Text> : null}
      {note ? <Text style={[styles.note, { color: note.tone === "danger" ? theme.danger : theme.muted }]} accessibilityLiveRegion="polite" testID="cloud-session-note">{note.text}</Text> : null}
      {startNotice}
      <Composer theme={theme} focused={focused} box={lines > 1 || hasFiles}>
        <CloudAttachmentTray attachments={attachments} disabled={busy === "send"} />
        <TextInput value={draft} onChangeText={setDraft} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
          onContentSizeChange={(event) => setLines(linesOf(event.nativeEvent.contentSize.height - INPUT_PAD))}
          editable={busy !== "send"} placeholder="Message" placeholderTextColor={theme.muted} multiline scrollEnabled textAlignVertical="top" maxLength={100_000}
          style={[composerControls.input, { color: theme.foreground }]} accessibilityLabel="Message this session" testID="cloud-session-draft" />
        <View style={composerControls.toolbar}>
          <View style={composerControls.choices}>
            <CloudAttachButton attachments={attachments} disabled={busy === "send"} />
          </View>
          <ComposerSend theme={theme} onPress={stopping ? () => stop(false) : () => void send()} stopping={stopping}
            disabled={!!busy || (!stopping && (!!sendBlockedReason || !hasDraft || attachments.preparing || startPending))} loading={busy === "send" || busy === "stop"}
            hint={sendBlockedReason}
            label={stopping ? "Stop this turn" : "Send to the session"} testID={stopping ? "cloud-session-stop" : "cloud-session-send"} />
        </View>
      </Composer>
    </View>
    <CloudTaskSheet {...tasks} />
    <Sheet visible={endSheet} onClose={() => showEndSheet(false)}>
      <SheetTitle>Couldn't reach the session's machine to stop this turn.</SheetTitle>
      <Footnote>End the whole session instead? Everything it did is kept, but it can't continue.</Footnote>
      {busy === "stop" ? <Busy /> : <>
        <SheetRow label="Try again" tone="primary" onPress={() => stop(true)} />
        <SheetRow label="End session" tone="danger" onPress={end} />
      </>}
      <SheetRow label="Cancel" onPress={() => showEndSheet(false)} />
    </Sheet>
    <CloudSessionMenu step={menu} title={title} canSleep={canSleep} target={row} onAsk={() => setMenu({ kind: "sideChats" })}
      onClose={() => setMenu(null)} onSleep={sleep} onEnd={archiveOrDelete} />
    <Sheet visible={askSheet && approvals.length > 0} onClose={() => setAskSheet(false)}>
      <SheetTitle>{approvals.length > 1 ? `${approvals.length} asks` : "Needs you"}</SheetTitle>
      <ScrollView style={styles.sheet} contentContainerStyle={styles.approvalList} keyboardShouldPersistTaps="handled">{cards(approvals)}</ScrollView>
    </Sheet>
    <Sheet visible={showTranscriptViews} onClose={() => setShowTranscriptViews(false)}>
      <SheetTitle>Transcript view</SheetTitle>
      {TRANSCRIPT_VIEWS.map((choice) => (
        <RemoteChoice key={choice.id} label={choice.label} detail={choice.detail} selected={choice.id === transcriptView.id}
          onPress={() => {
            haptic("selection");
            setTranscriptView(choice);
            savedView.save(choice.id);
            setShowTranscriptViews(false);
          }} />
      ))}
    </Sheet>
    {consent.sheet}
  </ScreenKeyboardAvoidingView>;
}

/**
 * The session is not in the signed-in organization (`session-elsewhere.ts`): the person's other organizations, each one
 * tap away. The switch is Settings' own (`use-switch-org.ts`); the screen then reads the session in the new one.
 */
function NotHere() {
  const { orgName } = useAuth();
  const { orgs, current } = useOrgs();
  const { pick, switching, problem } = useSwitchOrg(current);
  const shown = sessionElsewhere(orgs, orgName);
  return <Page>
    <Blank title={shown.title} body={shown.body} />
    {shown.choices.length ? <Section>
      {shown.choices.map((org) => <Row key={org.id} label={`Switch to ${orgLabel(org)}`} icon="org" tone="primary"
        accessory={switching === org.id ? <Busy /> : undefined} disabled={!!switching} onPress={() => void pick(org)} />)}
    </Section> : null}
    {problem ? <Footnote tone="danger">{problem}</Footnote> : null}
  </Page>;
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  transcript: { gap: 10, padding: 16 },
  head: { gap: 4 },
  dock: { gap: 4 },
  approvals: { maxHeight: 340 },
  approvalList: { gap: 10, paddingBottom: 8, paddingHorizontal: 16 },
  sheet: { maxHeight: 520 },
  count: { ...text.caption, fontFamily: font.medium },
  activity: { flexDirection: "row", alignItems: "center", gap: 2, minHeight: 28, paddingHorizontal: 18 },
  activityText: { ...text.caption, fontFamily: font.medium, flexShrink: 1 },
  note: { ...text.caption, fontFamily: font.regular, textAlign: "center", paddingHorizontal: 24 },
});
