import { CoreError, safeUrl, type Connection, type ModelEntry } from "@nexus/kit";
import { cloudFileProblem } from "@nexus/kit/cloud-relay";
import { cloudAgentForModel, defaultCloudModel, groupCloudModels, isValidRepo } from "@nexus/kit/cloud-session-helpers";
import { router, Stack, useIsFocused } from "expo-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { Keyboard, ScrollView, useWindowDimensions } from "react-native";
import { useAuth, useCore, useStored } from "@/auth";
import { CloudAttachButton, CloudAttachmentTray, useCloudAttachments } from "@/cloud-attachment-controls";
import { cloudRelayFiles } from "@/cloud-attachments";
import { agreeToCloudSend } from "@/cloud-consent";
import { CLOUD_OFF, cloudOff } from "@/cloud-off";
import { CloudPayerRow, useCloudPayer } from "@/cloud-payer-row";
import { CloudProjectPickerRow, useCloudProjectPicker } from "@/cloud-project-picker-row";
import { rememberCloudRepo } from "@/cloud-repo-picker";
import { CloudRepoPickerRow } from "@/cloud-repo-picker-row";
import { cloudSessionBody, cloudStartAttempt, cloudStartTarget, NO_REPO_UNAVAILABLE, noRepoRefusal, unavailablePayer, type CloudStartAttempt } from "@/cloud-session-start";
import { cloudError, sessionMissing } from "@/cloud-sessions";
import { CloudStartSourceRows, CloudTitleField, useCloudStartSource } from "@/cloud-start-fields";
import { keepCloudStartFiles } from "@/cloud-start-files";
import { useCloud } from "@/cloud-store";
import { clientIdentity, cloudDraft, forgetCloudDraft } from "@/connection-intent";
import { keptConsent, useConsentQuestion } from "@/consent-sheet";
import { haptic } from "@/haptics";
import { Field, Footnote, Loading, Page, Row, Section } from "@/list";
import { ProviderMark } from "@/provider-mark";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";
import { createCloudSteer } from "@/use-cloud-steer";
import { openWeb } from "@/web-links";

/**
 * Start a cloud session. Where this person can't use them, the page says so in place of the form (`cloud-off.ts`).
 */
export default function NewCloudSession() {
  const core = useCore();
  return <CloudForm key={clientIdentity(core)} />;
}

function CloudForm() {
  const core = useCore();
  const { ui } = useAuth();
  const focused = useIsFocused();
  const cloud = useCloud(core, focused);
  const { height } = useWindowDimensions();
  const [catalog, setCatalog] = useState<ModelEntry[]>();
  const [catalogError, setCatalogError] = useState("");
  const [catalogAttempt, setCatalogAttempt] = useState(0);
  const [handoff] = useState(() => cloudDraft(core));
  useEffect(() => { forgetCloudDraft(core, handoff); }, [core, handoff]);
  const { source, sources, select: selectSource, refuseNoRepo } = useCloudStartSource(!!handoff?.repo);
  const recentRepos = useStored<string[]>("choice", "cloud-recent-repos");
  const savedRecents = useMemo(() => recentRepos.load() ?? [], [recentRepos]);
  const [recentPicks, setRecentPicks] = useState<string[]>();
  const recents = recentPicks ?? savedRecents;
  const [repoInput, setRepoInput] = useState<{ kind: "picked" | "manual"; value: string }>();
  const repo = repoInput?.value ?? handoff?.repo ?? savedRecents[0] ?? "";
  const manualRepo = repoInput?.kind === "manual";
  const rememberRepo = (fullName: string) => {
    const next = rememberCloudRepo(recents, fullName);
    setRecentPicks(next);
    recentRepos.save(next);
  };
  const [prompt, setPrompt] = useState(handoff?.text ?? "");
  const attachments = useCloudAttachments(handoff?.attachments);
  const fileProblem = cloudFileProblem(attachments.items);
  const [title, setTitle] = useState("");
  const [selection, setSelection] = useState("");
  const [picker, setPicker] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const [githubAction, setGithubAction] = useState<"connect" | "choose">();
  const [connecting, setConnecting] = useState(false);
  // Gateway lists cloud sessions for an organization that has them off, and says so only when one starts.
  const [off, setOff] = useState(false);
  const [accounts, setAccounts] = useState<Connection[]>();
  const [githubAccount, setGithubAccount] = useState<string>();
  const connect = async () => {
    if (connecting) return;
    setConnecting(true);
    try {
      const url = safeUrl((await core.startOAuth("github", "user")).authorizeUrl);
      // Where `web-links.ts` says, so a page that buys something never opens (App Review 5.6).
      if (!url || !(await openWeb(url, { ui }))) throw new Error("Could not open GitHub authorization.");
    } catch (error) {
      if (active.current) setError(cloudError(error));
    } finally {
      if (active.current) setConnecting(false);
    }
  };
  const pending = useRef(false);
  const consent = useConsentQuestion(core);
  const last = useRef<CloudStartAttempt | null>(null);
  const active = useRef(false);
  useEffect(() => { active.current = true; return () => { active.current = false; }; }, []);
  const ready = cloud.availability === "ready" && !off;
  useEffect(() => {
    if (!ready) return;
    let current = true;
    void core.models({ status: "supported" }).then(
      ({ data }) => { if (current) setCatalog(data); },
      (error: unknown) => { if (current) setCatalogError(cloudError(error)); },
    );
    return () => { current = false; };
  }, [core, ready, catalogAttempt]);
  const groups = useMemo(() => groupCloudModels(catalog ?? []), [catalog]);
  const model = groups.flatMap(({ models }) => models).find(({ id }) => id === selection) ?? defaultCloudModel(groups);
  const agent = model && cloudAgentForModel(model);
  const pay = useCloudPayer(ready, agent);
  const projectPicker = useCloudProjectPicker(ready && source === "project");
  const project = projectPicker.selected;
  const target = cloudStartTarget({ source, repo, manual: manualRepo, projectId: project?.id });
  const chooseGithubAccount = async () => {
    setGithubAction("choose");
    try {
      const { connections } = await core.connections();
      if (active.current) setAccounts(connections.filter((item) =>
        item.connector === "github" && item.scope === "user" && item.status === "active" && item.kind === "oauth2" && !item.suspended,
      ));
    } catch (error) { if (active.current) setError(cloudError(error)); }
  };
  const submit = async () => {
    if (pending.current || !ready || !target || !model || !agent || !pay.payer || !prompt.trim() || attachments.preparing || fileProblem) return;
    const body = cloudSessionBody({ target, agent, model: model.id, prompt, title, payer: pay.payer });
    if (body.repo !== undefined && !isValidRepo(body.repo)) { haptic("error"); setError("Enter a GitHub repository as owner/name."); return; }
    // App Review 5.1.2(i): the prompt and files go to the model's provider. A decline keeps the draft and sends nothing.
    pending.current = true;
    Keyboard.dismiss();
    const allowed = await agreeToCloudSend(model.id, catalog ?? [], keptConsent, consent.ask).catch(() => false);
    if (!allowed || !active.current) { pending.current = false; return; }
    const files = cloudRelayFiles(attachments.items);
    const attempt = cloudStartAttempt(body, last.current);
    last.current = attempt;
    setSubmitting(true);
    setError("");
    setGithubAction(undefined);
    haptic("send");
    try {
      const session = await core.createCloudSession(body, { idempotencyKey: attempt.id, githubAccount });
      keepCloudStartFiles(core, session.id, files, async (target, text, files, queued) => {
        const steer = createCloudSteer(core);
        try {
          await steer.sendFiles(target, text, files, queued);
        } finally {
          steer.dispose();
        }
      });
      if (!active.current) return;
      if (body.repo) rememberRepo(body.repo);
      handoff?.started?.();
      haptic("success");
      router.replace({ pathname: "/cloud-sessions/[id]", params: { id: session.id } });
    } catch (error) {
      if (!active.current) return;
      if (noRepoRefusal(error, body)) {
        refuseNoRepo();
        setError(NO_REPO_UNAVAILABLE);
        haptic("error");
        return;
      }
      const projectMissing = source === "project" && sessionMissing(error);
      if (projectMissing) projectPicker.retry();
      else if (cloudOff(error)) { setOff(true); return; }
      setError(cloudError(error, source === "project" ? "project" : "list"));
      haptic("error");
      if (error instanceof CoreError) {
        if (error.code === "github_connection_required" || error.code === "credentials_required" || error.code === "connection_required" || error.code === "connection_expired") {
          setGithubAction("connect");
        } else if (error.code === "account_required") {
          await chooseGithubAccount();
        }
      }
    } finally {
      pending.current = false;
      if (active.current) setSubmitting(false);
    }
  };
  return <Page>
    <Stack.Screen options={{ title: "New Cloud session" }} />
    {cloud.availability === "unknown" ? <Loading /> : null}
    {cloud.availability === "off" || off ? <Footnote>{CLOUD_OFF}</Footnote> : null}
    {cloud.availability === "error" && !off ? <Section footer={cloud.error} footerTone="danger">
      <Row label="Retry" onPress={cloud.refresh} />
    </Section> : null}
    {ready ? <>
      <CloudStartSourceRows source={source} sources={sources} disabled={submitting} onSelect={(next) => {
        selectSource(next);
        setError("");
        setGithubAction(undefined);
      }} />
      {source !== "none" ? <Section title={source === "repository" ? "GitHub repository" : "Nexus project"}>
        {source === "project" ? <CloudProjectPickerRow picker={projectPicker} disabled={submitting} /> :
          <CloudRepoPickerRow selected={manualRepo ? undefined : repo} recents={recents} disabled={submitting}
            onPick={(fullName) => {
              setRepoInput({ kind: "picked", value: fullName });
              rememberRepo(fullName);
            }}
            onType={() => setRepoInput({ kind: "manual", value: repo })} />}
        {source === "repository" && manualRepo ? <Field value={repo} onChangeText={(value) => setRepoInput({ kind: "manual", value })}
          placeholder="owner/name" accessibilityLabel="GitHub repository"
          autoCorrect={false} autoCapitalize="none" editable={!submitting} maxLength={320} /> : null}
        <Row label="GitHub account" detail={accounts?.find((account) => account.account === githubAccount)?.name ?? "Automatic"}
          disabled={submitting || connecting} onPress={() => { haptic("tap"); void chooseGithubAccount(); }} chevron />
      </Section> : null}
      <Section title="Model">
        <Row label={model?.name ?? "Choose a model"} leading={model ? <ProviderMark model={model.id} /> : undefined}
          detail={groups.find((group) => group.agent === agent)?.agentLabel}
          disabled={!groups.length || submitting} onPress={() => { haptic("tap"); Keyboard.dismiss(); setPicker(true); }} chevron />
        <CloudPayerRow pay={pay} disabled={submitting} />
      </Section>
      {catalogError ? <Section footer={catalogError} footerTone="danger">
        <Row label="Retry loading models" onPress={() => { setCatalogError(""); setCatalogAttempt((n) => n + 1); }} />
      </Section> : catalog && !groups.length ? <Footnote>No models are available for Cloud sessions in this organization.</Footnote> : null}
      {agent && !pay.loading && !pay.payer ? <Footnote>{pay.unavailable ? unavailablePayer(pay.unavailable, pay.choices.length > 0) : "No payer is available for this model."}</Footnote> : null}
      <CloudTitleField title={title} onChange={setTitle} disabled={submitting} />
      <Section title="Prompt" footer={fileProblem} footerTone="danger">
        <Field value={prompt} onChangeText={setPrompt} accessibilityLabel="Cloud session prompt" placeholder="What should the agent do?"
          editable={!submitting} multiline textAlignVertical="top" style={{ minHeight: 112 }} maxLength={100_000} />
        <CloudAttachmentTray attachments={attachments} disabled={submitting} />
        <CloudAttachButton row attachments={attachments} disabled={submitting} />
      </Section>
      {githubAction === "choose" && accounts ? <Section title="GitHub account">
        <Row label="Automatic" selected={!githubAccount}
          onPress={() => { haptic("selection"); setGithubAccount(undefined); setGithubAction(undefined); }} />
        {!accounts.length ? <Row label="Connect GitHub" disabled={connecting}
          onPress={() => { haptic("tap"); void connect(); }} /> : null}
        {accounts.map((account) => <Row key={account.account} label={account.name} selected={account.account === githubAccount}
          onPress={() => { haptic("selection"); setGithubAccount(account.account); setGithubAction(undefined); }} />)}
      </Section> : null}
      <Section footer={error || undefined} footerTone="danger">
        {githubAction === "connect" ? <Row label={connecting ? "Opening GitHub…" : "Connect GitHub"} tone="primary" disabled={connecting}
          onPress={() => { haptic("tap"); void connect(); }} /> : null}
        <Row label={submitting ? "Starting…" : "Start in Cloud"} tone="primary"
          disabled={submitting || connecting || attachments.preparing || !!fileProblem || !target || !prompt.trim() || !model || !pay.payer}
          onPress={() => void submit()} />
      </Section>
    </> : null}
    <Sheet visible={picker} onClose={() => setPicker(false)}>
      <ScrollView style={{ maxHeight: height * 0.62 }} keyboardShouldPersistTaps="handled">
        {groups.map(({ agent, agentLabel, models }) => <Section key={agent} header={<SheetTitle>{agentLabel}</SheetTitle>}>
          {models.map((choice) => <SheetRow key={choice.id} label={choice.name} tone={choice.id === model?.id ? "primary" : "normal"}
            onPress={() => { haptic("selection"); setSelection(choice.id); setPicker(false); }} />)}
        </Section>)}
      </ScrollView>
    </Sheet>
    {consent.sheet}
  </Page>;
}
