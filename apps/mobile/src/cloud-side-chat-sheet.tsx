import type { CodeAction } from "@nexus/kit";
import type { RelaySideChat } from "@nexus/kit/cloud-relay";
import { useCallback, useMemo, useRef, useState, type ComponentRef } from "react";
import { Keyboard, ScrollView, StyleSheet, Text, View, useWindowDimensions } from "react-native";
import { useCore } from "@/auth";
import { cloudSideChats, sideChatNeedsYou, sideChatTranscript, type CloudSideChats as Route, type SideChatRead } from "@/cloud-side-chats";
import { cloudError } from "@/cloud-sessions";
import type { SteerTarget } from "@/cloud-steer";
import { CodeApprovalCard } from "@/code-controls";
import { ComposerSend, composerControls } from "@/composer-controls";
import { TextInput } from "@/controls";
import { haptic } from "@/haptics";
import { Footnote, Row } from "@/list";
import { Markdown } from "@/markdown";
import { SessionMark } from "@/nav-row";
import { SheetTitle } from "@/sheet";
import { font, text, useTheme } from "@/theme";
import { useCloudSteer } from "@/use-cloud-steer";
import { useSideChatAction, useSideChatRead } from "@/use-side-chat";

export function CloudSideChatSheet({ target: { sessionId, machineId, threadId } }: { target: SteerTarget }) {
  const core = useCore();
  const steer = useCloudSteer(core, `${machineId}:${threadId}`);
  const route = useMemo(() => cloudSideChats(steer, { sessionId, machineId, threadId }), [steer, sessionId, machineId, threadId]);
  const [chat, setChat] = useState<RelaySideChat>();
  return chat
    ? <SideChat route={route} chat={chat} onBack={() => setChat(undefined)} />
    : <SideChatList route={route} onOpen={setChat} />;
}

function SideChatList({ route, onOpen }: { route: Route; onOpen: (chat: RelaySideChat) => void }) {
  const { height } = useWindowDimensions();
  const list = useSideChatRead(route.list, 5_000);
  const action = useSideChatAction<"start">();
  return <>
    <SheetTitle>Side chats</SheetTitle>
    <Row label={action.busy ? "Opening side chat…" : "New side chat"} icon="plus" tone="primary" disabled={!!action.busy}
      onPress={() => {
        haptic("tap");
        void action.run("start", async () => onOpen(await route.start()));
      }} />
    <ScrollView style={{ maxHeight: height * 0.55 }} keyboardShouldPersistTaps="handled">
      {list.data?.map((chat) => {
        const needsYou = sideChatNeedsYou(chat);
        return <Row key={chat.id} label={chat.title || "Side chat"} value={needsYou ? "Needs you" : undefined}
          leading={needsYou ? <SessionMark state="needsYou" /> : undefined} chevron disabled={!!action.busy}
          onPress={() => { haptic("tap"); onOpen(chat); }} />;
      })}
      {!list.data && !list.problem ? <Footnote>Loading side chats…</Footnote> : null}
      {list.data?.length === 0 ? <Footnote>No side chats yet.</Footnote> : null}
    </ScrollView>
    {list.problem ? <><Footnote tone="danger">{list.problem}</Footnote><Row label="Retry" onPress={list.retry} /></> : null}
    {action.problem ? <Footnote tone="danger">{action.problem}</Footnote> : null}
  </>;
}

function SideChat({ route, chat, onBack }: { route: Route; chat: RelaySideChat; onBack: () => void }) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const scroll = useRef<ComponentRef<typeof ScrollView>>(null);
  const read = useCallback((held?: SideChatRead) => route.read(chat, held), [route, chat]);
  const transcript = useSideChatRead(read, 2_000);
  const view = useMemo(() => sideChatTranscript(chat, transcript.data?.events ?? []), [chat, transcript.data]);
  const [draft, setDraft] = useState("");
  const [answered, setAnswered] = useState<ReadonlySet<string>>(() => new Set());
  const action = useSideChatAction<"send" | "approve" | "close">();
  const send = () => {
    const question = draft.trim();
    if (!question) return;
    Keyboard.dismiss();
    haptic("send");
    void action.run("send", async () => {
      await route.send(chat, question);
      setDraft("");
      transcript.retry();
    });
  };
  const answer = (approval: CodeAction) => {
    if (approval.kind !== "approve") return;
    void action.run("approve", async () => {
      await route.approve(chat, approval);
      setAnswered((current) => new Set([...current, approval.requestId]));
      transcript.retry();
    });
  };

  return <>
    <SheetTitle>{chat.title || "Side chat"}</SheetTitle>
    <ScrollView ref={scroll} style={[styles.transcript, { maxHeight: height * 0.35 }]} contentContainerStyle={styles.messages}
      keyboardShouldPersistTaps="handled" onContentSizeChange={() => scroll.current?.scrollToEnd({ animated: false })}>
      {view.messages.map((message, index) => message.kind === "text"
        ? <Markdown key={index} source={message.text} />
        : <Text key={index} selectable style={[styles.question, { color: theme.foreground, backgroundColor: theme.fill }]}>{message.text}</Text>)}
      {view.approvals.filter((approval) => !answered.has(approval.requestId)).map((approval) =>
        <CodeApprovalCard key={approval.requestId} approval={approval} disabled={!!action.busy} onSubmit={answer} />)}
      {view.working && !view.approvals.length ? <Footnote>Working…</Footnote> : null}
      {view.error ? <Footnote tone="danger">{cloudError(new Error(view.error), "session")}</Footnote> : null}
      {!transcript.data && !transcript.problem ? <Footnote>Loading side chat…</Footnote> : null}
    </ScrollView>
    {transcript.problem ? <><Footnote tone="danger">{transcript.problem}</Footnote><Row label="Retry" onPress={transcript.retry} /></> : null}
    {action.problem ? <Footnote tone="danger">{action.problem}</Footnote> : null}
    <View style={[styles.composer, { borderColor: theme.border }]}>
      <TextInput value={draft} onChangeText={setDraft} editable={action.busy !== "send"} multiline scrollEnabled maxLength={100_000}
        placeholder={view.messages.length ? "Ask a follow-up…" : "Ask about this session…"} placeholderTextColor={theme.muted}
        accessibilityLabel="Message this side chat" style={[composerControls.input, styles.input, { color: theme.foreground }]} />
      <ComposerSend theme={theme} label="Send to side chat" onPress={send} disabled={!!action.busy || !draft.trim()} loading={action.busy === "send"} />
    </View>
    <Row label="Back to side chats" disabled={!!action.busy} onPress={() => { Keyboard.dismiss(); onBack(); }} />
    <Row label={action.busy === "close" ? "Closing side chat…" : "Close side chat"} disabled={!!action.busy} onPress={() => {
      Keyboard.dismiss();
      void action.run("close", async () => { await route.close(chat); onBack(); });
    }} />
  </>;
}

const styles = StyleSheet.create({
  transcript: { flexShrink: 1 },
  messages: { gap: 12, paddingHorizontal: 20, paddingBottom: 8 },
  question: { ...text.base, fontFamily: font.regular, alignSelf: "flex-end", borderRadius: 16, paddingHorizontal: 12, paddingVertical: 8 },
  composer: { marginHorizontal: 16, marginVertical: 4, borderWidth: StyleSheet.hairlineWidth, borderRadius: 20, flexDirection: "row", alignItems: "flex-end" },
  input: { flex: 1 },
});
