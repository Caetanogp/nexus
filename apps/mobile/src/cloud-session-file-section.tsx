import { CoreError, type CloudSessionFile, type CoreClient } from "@nexus/kit";
import { randomUUID } from "expo-crypto";
import { Directory, File, Paths } from "expo-file-system";
import { isAvailableAsync, shareAsync } from "expo-sharing";
import { fetch } from "expo/fetch";
import { useEffect, useRef, useState } from "react";
import { Modal, Platform, StyleSheet } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { WebView } from "react-native-webview";
import { cloudFileKind, cloudFileName, cloudFileSize } from "@/cloud-session-files";
import { haptic } from "@/haptics";
import { ImageViewer, type Viewed } from "@/images";
import { Busy, Row, Section } from "@/list";
import { useTheme } from "@/theme";
import { openWeb, webLinkKind } from "@/web-links";

const icons = { image: "photo", pdf: "pages", file: "file" } as const;
const expired = "This file link expired or is unavailable. Tap the file to try again.";
const failed = "Couldn’t open this file. Try again.";
type PreviewFile = { kind: "image" | "pdf"; image: Viewed; folder: Directory };

async function openInBrowser(url: string, signal: AbortSignal) {
  // The browser cannot report a storage error to the app. Check the response before opening it.
  const response = await fetch(url, { signal, headers: { Range: "bytes=0-0" } });
  await response.body?.cancel();
  if ([401, 403, 410].includes(response.status)) throw new Error(expired);
  if (!response.ok && response.status !== 416) throw new Error(failed);
  if (!signal.aborted && !await openWeb(url, { inApp: true })) throw new Error(failed);
}

function removeDownload(folder: Directory) {
  try {
    if (folder.exists) folder.delete();
  } catch {
    // The operating system can clear the cache.
  }
}

export function CloudSessionFileSection({ core, sessionId, files }: {
  core: CoreClient;
  sessionId: string;
  files: readonly CloudSessionFile[];
}) {
  const theme = useTheme();
  const [busy, setBusy] = useState<string>();
  const [problem, setProblem] = useState<string>();
  const [preview, setPreview] = useState<PreviewFile>();
  const transfer = useRef<AbortController | null>(null);
  useEffect(() => () => transfer.current?.abort(), []);
  useEffect(() => () => { if (preview) removeDownload(preview.folder); }, [preview]);

  const open = async (file: CloudSessionFile) => {
    if (transfer.current) return;
    const controller = new AbortController();
    const { signal } = controller;
    transfer.current = controller;
    haptic("tap");
    setBusy(file.id);
    setProblem(undefined);
    let folder: Directory | undefined;
    try {
      const { url } = await core.cloudSessionFile(sessionId, file.id, signal);
      if (signal.aborted) return;
      const linkKind = typeof url === "string" && url.startsWith("https://") && webLinkKind(url);
      if (!linkKind || linkKind === "purchase") throw new Error(failed);
      const kind = cloudFileKind(file);
      if (Platform.OS === "web" || (kind === "pdf" && Platform.OS !== "ios") || (kind === "file" && !await isAvailableAsync())) {
        if (!signal.aborted) await openInBrowser(url, signal);
        return;
      }
      if (signal.aborted) return;
      const name = cloudFileName(file.path);
      const safeName = name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, "_").replace(/^\.+/, "") || "File";
      folder = new Directory(Paths.cache, `nexus-cloud-file-${randomUUID()}`);
      folder.create();
      const target = new File(folder, kind === "pdf" ? "preview.pdf" : safeName);
      // Native FileSystem streams to disk so large files stay out of JavaScript memory.
      const saved = await File.downloadFileAsync(url, target, { signal });
      if (signal.aborted) return;
      if (kind === "file") {
        await shareAsync(saved.uri, { mimeType: file.contentType, dialogTitle: name });
      } else {
        setPreview({ kind, image: { key: file.id, uri: saved.uri, name, detail: cloudFileSize(file.size) }, folder });
        folder = undefined;
      }
    } catch (error) {
      if (!signal.aborted) {
        haptic("error");
        if (error instanceof CoreError && error.status === 404) setProblem("Gateway no longer has this file.");
        else if ((error instanceof CoreError && error.status === 410) ||
          (error instanceof Error && (error.message === expired || /\bstatus:? (401|403|410)\b/.test(error.message)))) setProblem(expired);
        else setProblem(failed);
      }
    } finally {
      transfer.current = null;
      if (!signal.aborted) setBusy(undefined);
      if (folder) removeDownload(folder);
    }
  };

  const close = () => setPreview(undefined);
  const previewFailed = () => { close(); setProblem(failed); };
  return <>
    <Section title="Files" footer={problem} footerTone="danger">
      {files.map((file) => (
        <Row key={file.id} label={cloudFileName(file.path)} value={cloudFileSize(file.size)} icon={icons[cloudFileKind(file)]}
          onPress={() => void open(file)} disabled={busy !== undefined} accessory={busy === file.id ? <Busy /> : undefined}
          accessibilityState={{ busy: busy === file.id, disabled: busy !== undefined }} />
      ))}
    </Section>
    {preview?.kind === "image" ? (
      <ImageViewer images={[preview.image]} index={0} onIndex={() => undefined} onClose={close} onImageError={previewFailed} />
    ) : null}
    {preview?.kind === "pdf" && preview.image.uri ? (
      <Modal animationType="slide" onRequestClose={close}>
        <SafeAreaView style={[styles.preview, { backgroundColor: theme.screen }]}>
          <Row label={preview.image.name} value="Close" onPress={close} accessibilityLabel="Close PDF" />
          <WebView source={{ uri: preview.image.uri }} allowingReadAccessToURL={preview.image.uri}
            originWhitelist={["*"]} onShouldStartLoadWithRequest={({ url }) => url === preview.image.uri}
            javaScriptEnabled={false} onError={previewFailed} />
        </SafeAreaView>
      </Modal>
    ) : null}
  </>;
}

const styles = StyleSheet.create({
  preview: { flex: 1 },
});
