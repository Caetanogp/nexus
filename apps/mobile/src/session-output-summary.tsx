import { CoreError } from "@nexus/kit";
import { useState } from "react";
import { ActivityIndicator, Image, Linking, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { haptic } from "@/haptics";
import { Icon } from "@/icon";
import { ImageViewer } from "@/images";
import { pressedFill, ripple } from "@/press";
import {
  ASK_FOR_PULL,
  ASK_TO_FIX,
  changedFileWords,
  checksWords,
  hasOutput,
  noPullWords,
  PULL_STATE_WORDS,
  tooLargeWords,
  updatedWords,
  type Preview,
  type PullRequest,
  type SessionOutput,
} from "@/session-output";
import { CloudLinkProblem } from "@/session-preview";
import { font, mono, text, useTheme, type Theme } from "@/theme";
import { openWeb, webLinkKind } from "@/web-links";

/**
 * A finished or paused session's Summary (DESIGN.md "Sessions on the phone", Summary): it answers "did it do the right
 * thing?" without code. It shows only the parts that exist, in this order: what changed in plain words; See it, the
 * preview card with Open preview and the screenshots as a strip, newest first (tap for full screen, swipe between them);
 * the changed files, which open Changes when available; the pull request row, which opens GitHub; and one quiet line that
 * sends code review to the desktop or the web. One more line says how many screenshots or events were too large to show,
 * under See it when screenshots were. The cloud desktop stays available while the agent works.
 *
 * `useSessionOutput` gives `output`, `atRest` and `openPreview`. `onAsk` fills the composer with Ask to fix's or Ask for
 * a pull request's words; it never sends.
 */
export function SessionOutputSummary({ output, atRest, openPreview, onAsk, onReview, onChanges, now, files, desktop }: {
  output: SessionOutput;
  atRest: boolean;
  /** A link the phone can open for the preview; absent when the session's machine forwards no port. */
  openPreview?: (preview: Preview) => Promise<string>;
  onAsk?: (text: string) => void;
  /** Opens the session on the desktop or the web. */
  onReview?: () => void;
  onChanges?: () => void;
  now?: number;
  files?: React.ReactNode;
  desktop?: React.ReactNode;
}) {
  const theme = useTheme();
  const [viewing, setViewing] = useState<number | null>(null);
  const showOutput = atRest && hasOutput(output);
  if (!showOutput && !(atRest && files) && !desktop) return null;
  const { summary, preview, screenshots, pr, changedFiles, tooLarge } = output;
  const showMedia = showOutput && (preview || screenshots.length || tooLarge.screenshots);
  const viewed = screenshots.map((shot) => ({ key: shot.id, uri: shot.uri, name: shot.caption, detail: "Screenshot" }));
  // One line: under See it when screenshots were left out, else above the foot.
  const leftOut = tooLargeWords(tooLarge);
  const leftOutLine = leftOut ? <Text style={[styles.small, { color: theme.muted }]}>{leftOut}</Text> : null;
  return (
    <View style={styles.summary} accessibilityLabel={showOutput ? "What this session produced" : undefined}>
      {showOutput && summary ? (
        <Part title="What changed" theme={theme}>
          <Text style={[styles.body, { color: theme.foreground }]} selectable>
            {summary.text}
          </Text>
          {summary.at !== null ? <Text style={[styles.small, { color: theme.tertiary }]}>{updatedWords(summary.at, now)}</Text> : null}
        </Part>
      ) : null}
      {showMedia || desktop ? (
        <Part title="See it" theme={theme}>
          {showMedia && preview ? <PreviewCard preview={preview} open={openPreview} thumbnail={screenshots[0]?.uri} theme={theme} /> : null}
          {desktop}
          {showMedia && screenshots.length ? (
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.strip} accessibilityLabel={`${screenshots.length} ${screenshots.length === 1 ? "screenshot" : "screenshots"}`}>
              {screenshots.map((shot, index) => (
                <Pressable
                  key={shot.id}
                  style={styles.shot}
                  onPress={() => {
                    haptic("tap");
                    setViewing(index);
                  }}
                  accessibilityRole="imagebutton"
                  accessibilityLabel={`Open screenshot: ${shot.caption}`}
                >
                  <Image source={{ uri: shot.uri }} style={[styles.shotImage, { backgroundColor: theme.fill, borderColor: theme.border }]} resizeMode="cover" />
                  <Text style={[styles.small, { color: theme.muted }]} numberOfLines={1}>
                    {shot.caption}
                  </Text>
                </Pressable>
              ))}
            </ScrollView>
          ) : null}
          {showMedia && tooLarge.screenshots ? leftOutLine : null}
          {showMedia ? <ImageViewer images={viewed} index={viewing} onIndex={setViewing} onClose={() => setViewing(null)} /> : null}
        </Part>
      ) : null}
      {showOutput && onChanges && changedFiles ? (
        <Pressable
          onPress={onChanges}
          android_ripple={ripple(theme)}
          style={({ pressed }) => [styles.pull, pressed && pressedFill(theme)]}
          accessibilityRole="button"
          accessibilityHint="Opens Changes"
        >
          <Text style={[styles.body, styles.grow, { color: theme.foreground }]}>{changedFileWords(changedFiles)}</Text>
          <Icon name="chevron" size={16} color={theme.tertiary} />
        </Pressable>
      ) : null}
      {showOutput && pr ? (
        <Part title="Pull request" theme={theme}>
          <PullRow pr={pr} theme={theme} />
          {pr.checks?.state === "failing" && onAsk ? <Button label="Ask to fix" theme={theme} onPress={() => onAsk(ASK_TO_FIX)} /> : null}
        </Part>
      ) : showOutput && changedFiles ? (
        <Part title="Pull request" theme={theme}>
          <Text style={[styles.body, { color: theme.muted }]}>{onChanges ? "No pull request yet" : noPullWords(changedFiles)}</Text>
          {onAsk ? <Button label="Ask for a pull request" theme={theme} onPress={() => onAsk(ASK_FOR_PULL)} /> : null}
        </Part>
      ) : null}
      {showOutput && !tooLarge.screenshots ? leftOutLine : null}
      {atRest ? files : null}
      {showOutput && (onReview ? (
        <Pressable onPress={onReview} accessibilityRole="link" hitSlop={8} style={styles.foot}>
          <Text style={[styles.small, { color: theme.tertiary }]}>Review the code on the desktop or the web</Text>
        </Pressable>
      ) : !onChanges || !changedFiles ? (
        <Text style={[styles.small, styles.foot, { color: theme.tertiary }]}>Review the code on the desktop or the web</Text>
      ) : null)}
    </View>
  );
}

function Part({ title, theme, children }: { title: string; theme: Theme; children: React.ReactNode }) {
  return (
    <View style={styles.part}>
      <Text style={[styles.title, { color: theme.tertiary }]} accessibilityRole="header">
        {title}
      </Text>
      <View style={[styles.card, { backgroundColor: theme.card, borderColor: theme.border }]}>{children}</View>
    </View>
  );
}

type Opening = { kind: "idle" } | { kind: "starting" } | { kind: "failed"; text: string };

/** The running app: its address, and Open preview in the in-app browser once its machine gives a link. */
function PreviewCard({ preview, open, thumbnail, theme }: { preview: Preview; open?: (preview: Preview) => Promise<string>; thumbnail?: string; theme: Theme }) {
  const [opening, setOpening] = useState<Opening>({ kind: "idle" });
  const start = async () => {
    if (!open || opening.kind === "starting") return;
    haptic("tap");
    setOpening({ kind: "starting" });
    try {
      const url = await open(preview);
      setOpening({ kind: "idle" });
      // Where `web-links.ts` says, so a page that buys something never opens (App Review 5.6).
      if (!(await openWeb(url))) throw new Error("The preview didn't open.");
    } catch (error) {
      haptic("error");
      setOpening({ kind: "failed", text: previewProblem(error) });
    }
  };
  return (
    <View style={styles.preview}>
      <View style={styles.previewHead}>
        {thumbnail ? (
          <Image source={{ uri: thumbnail }} style={[styles.thumb, { backgroundColor: theme.fill }]} resizeMode="cover" accessibilityIgnoresInvertColors />
        ) : (
          <View style={[styles.thumb, styles.thumbIcon, { backgroundColor: theme.fill }]}>
            <Icon name="globe" size={18} color={theme.muted} />
          </View>
        )}
        <View style={styles.grow}>
          <Text style={[styles.body, { color: theme.foreground }]}>Preview</Text>
          <Text style={[styles.address, { color: theme.muted }]} numberOfLines={1}>
            {preview.label}
          </Text>
        </View>
      </View>
      {open ? (
        <Button label={opening.kind === "starting" ? "Starting the preview…" : "Open preview"} theme={theme} busy={opening.kind === "starting"} disabled={opening.kind === "starting"} onPress={() => void start()} link />
      ) : (
        <Text style={[styles.small, { color: theme.muted }]}>It runs on the computer. Open it there.</Text>
      )}
      {opening.kind === "failed" ? (
        <Text style={[styles.small, { color: theme.danger }]} accessibilityRole="alert">
          {opening.text}
        </Text>
      ) : null}
    </View>
  );
}

function previewProblem(error: unknown): string {
  if (error instanceof CloudLinkProblem) return error.message;
  if (error instanceof CoreError && error.code === "cloud_trial_no_links") return "The cloud trial can't open previews.";
  if (error instanceof CoreError && error.status === 503) return "The machine is still starting. Try again in a moment.";
  return "The preview didn't open. Try again.";
}

/** One row: the title, #number and repository, the state and the checks. It opens GitHub, in its app when installed. */
function PullRow({ pr, theme }: { pr: PullRequest; theme: Theme }) {
  const state = [pr.state ? PULL_STATE_WORDS[pr.state] : null, pr.checks ? checksWords(pr.checks) : null].filter(Boolean).join(" · ");
  return (
    <Pressable
      onPress={() => {
        haptic("tap");
        // The system opens it, so GitHub's app can, but never a page that buys something (App Review 5.6).
        const kind = webLinkKind(pr.url);
        if (kind && kind !== "purchase") void Linking.openURL(pr.url).catch(() => undefined);
      }}
      android_ripple={ripple(theme)}
      style={({ pressed }) => [styles.pull, pressed && pressedFill(theme)]}
      accessibilityRole="link"
      accessibilityLabel={`Pull request ${pr.number}: ${pr.title ?? pr.repo}${state ? `, ${state}` : ""}`}
      accessibilityHint="Opens it on GitHub"
    >
      <View style={styles.grow}>
        <Text style={[styles.body, { color: theme.foreground }]} numberOfLines={2}>
          {pr.title ?? `Pull request #${pr.number}`}
        </Text>
        <Text style={[styles.small, { color: theme.muted }]} numberOfLines={1}>
          #{pr.number} · {pr.repo}
        </Text>
        {state ? <Text style={[styles.small, { color: pr.checks?.state === "failing" ? theme.danger : theme.muted }]}>{state}</Text> : null}
      </View>
      <Icon name="chevron" size={16} color={theme.tertiary} />
    </Pressable>
  );
}

/** The phone board's quiet button (`approval-card.tsx`): 38 pt, 12 pt round, on the fill. */
function Button({ label, theme, onPress, disabled, busy, link }: { label: string; theme: Theme; onPress: () => void; disabled?: boolean; busy?: boolean; link?: boolean }) {
  return (
    <Pressable
      style={({ pressed }) => [styles.button, { backgroundColor: theme.fill }, pressed && !ripple(theme) && styles.pressed, disabled && styles.disabled]}
      android_ripple={ripple(theme)}
      onPress={onPress}
      disabled={disabled}
      accessibilityRole={link ? "link" : "button"}
      accessibilityState={{ disabled: !!disabled, busy: !!busy }}
    >
      {busy ? <ActivityIndicator size="small" color={theme.muted} /> : null}
      <Text style={[styles.buttonText, { color: theme.foreground }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  summary: { gap: 16 },
  part: { gap: 6 },
  title: { ...text.caption, fontFamily: font.medium, paddingHorizontal: 4 },
  // As the approval card: raised with a hairline, never coloured.
  card: { paddingVertical: 14, paddingHorizontal: 16, gap: 12, borderRadius: 18, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth },
  body: { ...text.base, fontFamily: font.regular },
  small: { ...text.sm, fontFamily: font.regular },
  address: { ...text.xs, fontFamily: mono },
  grow: { flex: 1, gap: 2 },
  preview: { gap: 12 },
  previewHead: { flexDirection: "row", alignItems: "center", gap: 12 },
  thumb: { width: 56, height: 40, borderRadius: 8, borderCurve: "continuous" },
  thumbIcon: { alignItems: "center", justifyContent: "center" },
  strip: { gap: 10 },
  shot: { width: 168, gap: 6 },
  shotImage: { width: 168, height: 105, borderRadius: 12, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth },
  pull: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 44, marginHorizontal: -8, paddingHorizontal: 8, paddingVertical: 4, borderRadius: 12, borderCurve: "continuous" },
  button: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 6, height: 38, paddingHorizontal: 12, borderRadius: 12, borderCurve: "continuous" },
  pressed: { opacity: 0.7 },
  disabled: { opacity: 0.5 },
  buttonText: { fontSize: 15, lineHeight: 20, fontFamily: font.regular },
  foot: { alignSelf: "center", paddingVertical: 4 },
});
