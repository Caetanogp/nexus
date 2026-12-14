import type { CoreClient } from "@nexus/kit";
import { relayCommit, relayDiffTargets, relayPullRequest } from "@nexus/kit/cloud-relay";
import { useEffect, useRef, useState } from "react";
import { Keyboard, View } from "react-native";
import { CloudChangeForm, type ChangeForm } from "@/cloud-change-form";
import { readCloudChanges } from "@/cloud-changes";
import { CloudFileDiff } from "@/cloud-file-diff";
import { cloudError } from "@/cloud-sessions";
import type { SteerTarget } from "@/cloud-steer";
import { haptic } from "@/haptics";
import { Blank, Footnote, Page, Row, Section } from "@/list";
import { pullRequestFromUrl } from "@/session-output";
import { useCloudPull } from "@/use-cloud-pull";
import { useCloudSteer } from "@/use-cloud-steer";

type Changes = Awaited<ReturnType<typeof readCloudChanges>>;
type Read = { kind: "loading" | "waking" } | { kind: "error"; message: string } | { kind: "ready"; changes: Changes };

export function CloudChangesScreen({ core, target, title, body, hasPull }: {
  core: CoreClient;
  target: SteerTarget;
  title: string;
  body: string;
  hasPull: boolean;
}) {
  const steer = useCloudSteer(core, `${target.machineId}:${target.threadId}`);
  const { pull, remember } = useCloudPull(core, target);
  const [read, setRead] = useState<Read>({ kind: "loading" });
  const [revision, setRevision] = useState(0);
  const [selected, setSelected] = useState<string>();
  const [form, setForm] = useState<ChangeForm>();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [note, setNote] = useState<string>();
  const mounted = useRef(false);
  const formOpen = useRef(false);
  const writing = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    let active = true;
    setRead({ kind: "loading" });
    void steer.runOnMachine(target, readCloudChanges, () => {
      if (active) setRead({ kind: "waking" });
    }).then(
      (changes) => { if (active) setRead({ kind: "ready", changes }); },
      (error: unknown) => { if (active) setRead({ kind: "error", message: cloudError(error, "session") }); },
    );
    return () => { active = false; };
  }, [steer, target, revision]);

  const refresh = () => {
    if (!formOpen.current && !writing.current) setRevision((value) => value + 1);
  };
  const show = (next: ChangeForm | undefined) => {
    formOpen.current = !!next;
    setProblem(undefined);
    setForm(next);
  };
  const close = () => { if (!writing.current) show(undefined); };

  const submit = async () => {
    const message = form?.title.trim();
    if (!form || !message || !formOpen.current || writing.current) return;
    if (form.kind === "pull" && (hasPull || pull)) return;
    Keyboard.dismiss();
    writing.current = true;
    setBusy(true);
    setProblem(undefined);
    try {
      if (form.kind === "commit") {
        const hash = await steer.runOnMachine(target, async (relay, threadId) => {
          await relayCommit(relay, { threadId, message, push: form.push });
          // The commit returns Git state. Read HEAD for the receipt even if the diff hasn't refreshed yet.
          const targets = await relayDiffTargets(relay, { threadId }).catch(() => undefined);
          return targets?.commits[0]?.short;
        });
        if (!mounted.current) return;
        setNote(`Committed${hash ? ` ${hash}` : ""}${form.push ? " and pushed" : ""}`);
      } else {
        const thread = await steer.runOnMachine(target, (relay, threadId) =>
          relayPullRequest(relay, { threadId, title: message, body: form.body.trim() }),
        );
        if (!mounted.current) return;
        const opened = pullRequestFromUrl(thread.worktree?.pullRequest ?? "", message);
        if (!opened) throw new Error("The host did not return a pull request link.");
        remember({ ...opened, state: "open" });
        setNote("Pull request opened");
      }
      haptic("success");
      show(undefined);
      setRevision((value) => value + 1);
    } catch (error) {
      if (mounted.current) {
        haptic("error");
        setProblem(cloudError(error, "session"));
      }
    } finally {
      writing.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  if (read.kind === "error") return <Blank title="Couldn’t load changes" body={note ? `${note}. ${read.message}` : read.message}
    action={{ label: "Retry", onPress: refresh }} />;
  if (read.kind !== "ready") return <Blank title={read.kind === "waking" ? "Waking…" : "Loading changes…"} body={note} />;

  const { git, targets, files, truncated } = read.changes;
  const branch = git.branch ?? (git.repos === null ? "Detached HEAD" : "No Git branch");
  const tracking = git.upstream;
  const base = (git.base?.name ?? targets.base)?.replace(/^origin\//, "") ?? null;
  const dirty = git.uncommitted ? git.uncommitted.files > 0 : git.repos === null && files.length > 0;
  return (
    <Page onRefresh={refresh}>
      <Section>
        <Row label={branch} monoLabel value={tracking ? `↑${tracking.ahead} ↓${tracking.behind}` : undefined} monoValue
          accessibilityLabel={tracking ? `${branch}, ${tracking.ahead} ahead, ${tracking.behind} behind` : branch} />
      </Section>
      <Section footer={note}>
        <Row label="Commit" tone="primary" disabled={busy || !dirty} onPress={() => show({ kind: "commit", title, push: false })} />
        {hasPull || pull ? null : <Row label="Open pull request" tone="primary" disabled={busy}
          onPress={() => show({ kind: "pull", title, body })} />}
      </Section>
      <Section footer={truncated ? "The diff was shortened." : undefined}>
        {files.map((file) => {
          const expanded = selected === file.path;
          return (
            <View key={file.path}>
              <Row label={file.path} monoLabel value={`+${file.added} −${file.removed}`} monoValue chevron={!expanded}
                accessibilityLabel={`${file.path}, ${file.added} added, ${file.removed} removed`}
                accessibilityState={{ expanded }}
                onPress={() => { haptic("tap"); setSelected(expanded ? undefined : file.path); }} />
              {expanded ? <CloudFileDiff file={file} /> : null}
            </View>
          );
        })}
      </Section>
      {files.length ? null : <Footnote>No files changed.</Footnote>}
      <CloudChangeForm form={form} busy={busy} error={problem} base={base} onChange={setForm} onClose={close} onSubmit={() => void submit()} />
    </Page>
  );
}
