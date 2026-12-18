import { heldSessionNotice, KEEP_END_TO_END, PRIVACY_LINK_TEXT, START_NOW, type SessionEncryption } from "@nexus/kit/held-sessions";
import { useEffect, useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useCore, useStored } from "@/auth";
import { open } from "@/markdown";
import { font, text, useTheme } from "@/theme";

const NOT_SAVED = "Nexus did not save your choice. Try again.";

/**
 * The notice that Nexus servers hold the organization's Remote control sessions (`@nexus/kit/held-sessions`), at the
 * top of Settings. An owner or admin of a company organization chooses: Keep end-to-end encryption, or Start now. Any
 * other member reads it. A personal account reads it with a link to the privacy policy. Dismiss hides it on this phone
 * for this organization (`useStored`), until Gateway sends a new date.
 */
export function HeldSessionNotice({ admin, org }: { admin: boolean; org?: string }) {
  const core = useCore();
  const theme = useTheme();
  const stored = useStored<string[]>("choice", "held-session-notice");
  const [state, setState] = useState<SessionEncryption>();
  const [dismissed, setDismissed] = useState<string[]>(() => stored.load() ?? []);
  const [busy, setBusy] = useState(false);
  const [chosen, setChosen] = useState(false);
  const [problem, setProblem] = useState<string>();

  useEffect(() => {
    let live = true;
    setState(undefined);
    setChosen(false);
    setDismissed(stored.load() ?? []);
    core.sessionEncryption().then((read) => { if (live) setState(read); }, () => undefined);
    return () => { live = false; };
  }, [core, org, stored]);

  const notice = chosen ? null : heldSessionNotice(state, admin);
  if (!notice || dismissed.includes(notice.key)) return null;

  const dismiss = () => {
    const next = [...dismissed, notice.key];
    setDismissed(next);
    stored.save(next);
  };
  const choose = (endToEnd: boolean) => {
    setBusy(true);
    setProblem(undefined);
    core.setSessionEncryption(endToEnd).then(
      () => setChosen(true),
      () => setProblem(NOT_SAVED),
    ).finally(() => setBusy(false));
  };

  return (
    <View style={[styles.notice, { backgroundColor: theme.card, borderColor: theme.separator }]} accessibilityLiveRegion="polite">
      <Text style={[styles.body, { color: theme.foreground }]}>{notice.text}</Text>
      {notice.kind === "personal" ? (
        <Pressable onPress={() => open(notice.link)} accessibilityRole="link" hitSlop={8}>
          <Text style={[styles.link, { color: theme.foreground }]}>{PRIVACY_LINK_TEXT}</Text>
        </Pressable>
      ) : null}
      {problem ? <Text style={[styles.problem, { color: theme.danger }]}>{problem}</Text> : null}
      <View style={styles.actions}>
        {notice.kind === "decide" ? (
          <>
            <Choice label={KEEP_END_TO_END} disabled={busy} strong onPress={() => choose(true)} />
            <Choice label={START_NOW} disabled={busy} onPress={() => choose(false)} />
          </>
        ) : null}
        <Choice label="Dismiss" disabled={busy} onPress={dismiss} />
      </View>
    </View>
  );
}

function Choice({ label, disabled, strong, onPress }: { label: string; disabled?: boolean; strong?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Pressable
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      hitSlop={6}
      style={[styles.choice, { backgroundColor: strong ? theme.foreground : theme.glassFill, opacity: disabled ? 0.45 : 1 }]}
    >
      <Text style={[styles.choiceText, { color: strong ? theme.card : theme.foreground }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  // The composer notice's card (`plan-notice.tsx`): radius 14, padding 14, a 1 px edge.
  notice: { borderRadius: 14, borderCurve: "continuous", borderWidth: 1, padding: 14, gap: 10 },
  body: { fontSize: 15, lineHeight: 20, fontFamily: font.regular },
  link: { ...text.sm, fontFamily: font.medium, textDecorationLine: "underline" },
  problem: { ...text.sm, fontFamily: font.regular },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  choice: { minHeight: 36, paddingHorizontal: 14, borderRadius: 18, alignItems: "center", justifyContent: "center" },
  choiceText: { ...text.sm, fontFamily: font.medium },
});
