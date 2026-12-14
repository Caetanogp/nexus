import { answerTexts, rememberedNotes, safeUrl, type AgentMessage, type AgentRemembered } from "@nexus/kit";
import { useState, type ReactNode } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { answerLine, sourcesOf } from "@/agent-chat";
import { ApprovalCard, type DecideWrite, type EditWrite } from "@/approval-card";
import { useAuth } from "@/auth";
import { connectCards, sessionCards } from "@/assistant-cards";
import { ConnectCard } from "@/connect-card";
import { Markdown, open } from "@/markdown";
import { messageStyles } from "@/messages";
import { refusalWords } from "@/plan";
import { ProviderMark } from "@/provider-mark";
import { afterUndo, rememberedRow, type RememberedState } from "@/remembered";
import { TextCard } from "@/text-card";
import { font, mono, text, type Theme } from "@/theme";
import { SessionCard } from "@/thread-cards";
import { useAssistantName } from "@/use-assistant-name";
import { messageConsent } from "@/write-consent";
import { WriteConsentPrompt } from "@/write-consent-prompt";

/**
 * One message of Nexus's reply (S2.5), as Nexus UI's `AgentReplyView` draws it (S2.4): an answer with its sources
 * and the line under it, a refusal, a notice, the notes it keeps, and a write that waits for you. An answer that needed
 * an account the person has not connected ends with a Connect card for each (A6·e, `connect-card.tsx`). A write that
 * waits is the approval card (A9, `approval-card.tsx`): with `decide`, the person approves or declines it in the
 * thread; without, its link opens Nexus UI's approval page in the browser. `line: false` leaves out the line under an
 * answer, for an answer read back (`entriesOf`). The Assistant's thread draws an answer as a session's prose, full
 * width with no bubble (`assistant-bubbles.tsx`). An answer's sessions end it with their link cards
 * (A1·5, `thread-cards.tsx`). A text Nexus prepared is its text card (`text-card.tsx`). A refusal of a write that needs the person's
 * consent at the service ends with the write consent prompt. A note Nexus kept, told or learned, ends the reply with
 * its "Remembered" row and Undo (P-156, `remembered.ts`).
 */
export function AgentReply({
  message,
  name,
  theme,
  line = true,
  decide,
  edit,
}: {
  message: AgentMessage;
  name: (model: string) => string;
  theme: Theme;
  line?: boolean;
  decide?: DecideWrite;
  edit?: EditWrite;
}) {
  const assistant = useAssistantName();
  switch (message.kind) {
    case "answer": {
      const sources = sourcesOf(message);
      const connects = [
        ...connectCards(message, assistant).map((view) => <ConnectCard key={view.connector} view={view} theme={theme} />),
        ...sessionCards(message).map((card) => <SessionCard key={`${card.title}:${card.url ?? card.line}`} card={card} theme={theme} />),
        // A text Nexus prepared: the person checks it and sends it from Messages.
        ...answerTexts(message).map((card) => <TextCard key={`${card.to}:${card.text}`} card={card} theme={theme} />),
      ];
      return (
        <View style={messageStyles.answer}>
          <Markdown source={message.text} linkHosts />
          {sources.length ? <Sources sources={sources} theme={theme} /> : null}
          {message.aiNotice ? <Text style={[styles.quiet, { color: theme.muted }]}>AI can make mistakes. Check what matters.</Text> : null}
          {line ? (
            <View style={messageStyles.metaRow}>
              {message.model ? <ProviderMark model={message.model} size={12} /> : null}
              <Text style={[messageStyles.meta, { color: theme.muted }]}>{answerLine(message, name).join(" · ")}</Text>
            </View>
          ) : null}
          {connects.length ? <View style={styles.cards}>{connects}</View> : null}
          <RememberedRows message={message} theme={theme} />
        </View>
      );
    }
    case "refused": {
      // A write that needs the person's consent at the service first: the prompt under the refusal.
      const consent = messageConsent(message);
      const refused = <Refused detail={message.detail} theme={theme} />;
      if (!consent) return refused;
      return (
        <View>
          {refused}
          <WriteConsentPrompt consent={consent} theme={theme} />
        </View>
      );
    }
    case "pending_action":
      return <ApprovalCard message={message} theme={theme} decide={decide} edit={edit} />;
    case "notice": {
      // "Remember that…" kept a note (P-156): its row with Undo says what was kept.
      if (rememberedNotes(message).length) {
        return (
          <View style={messageStyles.answer}>
            <RememberedRows message={message} theme={theme} />
          </View>
        );
      }
      // The agent writes a notice in Markdown (discover's list, a capability's name in bold), as it writes answers.
      return (
        <Note theme={theme}>
          <Markdown source={message.text} linkHosts />
        </Note>
      );
    }
    case "insight": {
      const url = safeUrl(message.url);
      return (
        <Note theme={theme}>
          <Markdown source={message.text} linkHosts />
          {url ? <LinkText label="Open it" url={url} theme={theme} /> : null}
        </Note>
      );
    }
    case "memories":
      return (
        <Note theme={theme}>
          {!message.enabled ? (
            <Text style={[styles.body, { color: theme.foreground }]}>Notes are off: {assistant} keeps nothing about you.</Text>
          ) : message.notes.length ? (
            <>
              <Text style={[styles.body, { color: theme.foreground }]}>What {assistant} keeps about you:</Text>
              {message.notes.map((note) => (
                <Text key={`${note.createdAt}:${note.text}`} style={[styles.body, { color: theme.foreground }]}>
                  {"• "}
                  {note.text}
                </Text>
              ))}
            </>
          ) : (
            <Text style={[styles.body, { color: theme.foreground }]}>{assistant} keeps no notes about you yet.</Text>
          )}
        </Note>
      );
    case "forgotten":
      return (
        <Note theme={theme}>
          <Text style={[styles.body, { color: theme.foreground }]}>
            {assistant} forgot {message.count} {message.count === 1 ? "note" : "notes"}.
          </Text>
        </Note>
      );
    case "error":
      return (
        <Text style={[styles.body, styles.error, { color: theme.danger }]} accessibilityRole="alert">
          {message.cut ? "The answer was cut off before it finished." : `${assistant} could not finish this answer.`}
          {message.requestId ? ` Request ${message.requestId}.` : ""}
        </Text>
      );
    default:
      return null;
  }
}

/** An answer's sources, numbered, each opening in the browser. */
function Sources({ sources, theme }: { sources: { title: string; url: string }[]; theme: Theme }) {
  return (
    <View style={[styles.sources, { borderColor: theme.border }]} accessibilityLabel="Sources">
      <Text style={[styles.label, { color: theme.muted }]}>Sources</Text>
      {sources.map((source, i) => (
        <Pressable key={source.url} style={styles.source} onPress={() => open(source.url)} accessibilityRole="link" accessibilityHint="Opens it in the browser">
          <Text style={[styles.sourceN, { color: theme.muted }]}>{i + 1}</Text>
          <Text style={[styles.sourceTitle, { color: theme.primary }]} numberOfLines={2}>
            {source.title}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

/** The notes the message says Nexus kept, each a row with Undo; nothing for a message that kept none. */
function RememberedRows({ message, theme }: { message: AgentMessage; theme: Theme }) {
  const notes = rememberedNotes(message);
  if (!notes.length) return null;
  return (
    <View style={styles.remembered}>
      {notes.map((note) => (
        <RememberedRow key={note.id} note={note} theme={theme} />
      ))}
    </View>
  );
}

/** One kept note: Undo forgets it at once, and the row says it is forgotten. */
function RememberedRow({ note, theme }: { note: AgentRemembered; theme: Theme }) {
  const { agent } = useAuth();
  const [state, setState] = useState<RememberedState>("kept");
  const row = rememberedRow(note, state);
  const undo = () => {
    if (!agent) return setState("failed");
    setState("forgetting");
    agent.changeMemory({ forget: note.id }).then(
      (change) => setState(afterUndo(change)),
      () => setState(afterUndo(undefined)),
    );
  };
  return (
    <View style={styles.rememberedRow} accessibilityLiveRegion="polite">
      <Text style={[styles.quiet, styles.rememberedText, { color: theme.muted }]}>{row.text}</Text>
      {row.action ? (
        <Pressable onPress={undo} accessibilityRole="button" accessibilityHint="Forgets this note" hitSlop={8}>
          <Text style={[styles.quiet, styles.underline, { color: theme.primary }]}>{row.action}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/** A reply that is not an answer: on a card, with its label above it. */
function Note({ theme, label, children }: { theme: Theme; label?: string; children: ReactNode }) {
  return (
    <View style={[styles.note, { backgroundColor: theme.card, borderColor: theme.border }]} accessibilityRole="summary">
      {label ? <Text style={[styles.label, { color: theme.muted }]}>{label}</Text> : null}
      {children}
    </View>
  );
}

/**
 * A refusal, in the agent's words, unless they send the person to pay (`refusalWords`). No link to billing: the app
 * points to no purchase outside it (App Review 3.1.1).
 */
function Refused({ detail, theme }: { detail: string; theme: Theme }) {
  return (
    <Note theme={theme} label="Refused">
      <Text style={[styles.body, { color: theme.foreground }]}>{refusalWords(detail)}</Text>
    </Note>
  );
}

function LinkText({ label, url, theme }: { label: string; url: string; theme: Theme }) {
  return (
    <Pressable onPress={() => open(url)} accessibilityRole="link" hitSlop={8}>
      <Text style={[styles.body, styles.underline, { color: theme.primary }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  body: { ...text.base, fontFamily: font.regular },
  quiet: { ...text.sm, fontFamily: font.regular },
  code: { ...text.xs, fontFamily: mono },
  label: { ...text.xs, fontFamily: font.medium },
  underline: { textDecorationLine: "underline" },
  error: { marginBottom: 20, paddingHorizontal: 4 },
  note: { marginBottom: 20, padding: 14, gap: 6, borderRadius: 16, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth },
  sources: { marginTop: 12, borderTopWidth: StyleSheet.hairlineWidth, paddingTop: 10, gap: 6 },
  source: { flexDirection: "row", gap: 10, minHeight: 36, alignItems: "center" },
  sourceN: { ...text.xs, fontFamily: font.medium, minWidth: 14, fontVariant: ["tabular-nums"] },
  sourceTitle: { ...text.sm, fontFamily: font.medium, flex: 1, textDecorationLine: "underline" },
  cards: { marginTop: 6, gap: 6 },
  remembered: { marginTop: 8, gap: 4 },
  rememberedRow: { flexDirection: "row", alignItems: "baseline", gap: 10 },
  rememberedText: { flexShrink: 1 },
});
