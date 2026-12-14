import { newIdempotencyKey } from "@nexus/kit";
import { CLOUD_FILE_COUNT_ERROR, CLOUD_FILE_LIMITS, cloudFileProblem, cloudFileTooLarge } from "@nexus/kit/cloud-relay";
import { File } from "expo-file-system";
import { useRef, useState } from "react";
import { Keyboard, Platform } from "react-native";
import { discardCachedAttachment, pickComposerImages, pickDocuments, prepareComposerImage, type AttachFrom, type PickedImage } from "./attachment-picker";
import type { CloudAttachment } from "./cloud-attachments";
import { ComposerPicker, composerControls } from "./composer-controls";
import { haptic } from "./haptics";
import { Icon } from "./icon";
import { attachFrom, ImageTray } from "./images";
import { Footnote, Row } from "./list";
import { FileChips } from "./pasted-files";
import { Sheet, SheetRow, SheetTitle } from "./sheet";
import { shownError } from "./shown-error";
import { useTheme } from "./theme";

const LABEL = "Attach photos or files";
type Source = AttachFrom | "files";
type PickedFile = PickedImage & { size?: number };
const PHOTO_TYPES = new Set(["image/jpeg", "image/png", "image/webp", "image/gif", "image/heic", "image/heif"]);

export function useCloudAttachments(initial?: readonly CloudAttachment[]) {
  const [items, setItems] = useState<readonly CloudAttachment[]>(initial ?? []);
  const [preparing, setPreparing] = useState(false);
  const [problem, setProblem] = useState<string>();
  const picking = useRef(false);

  const pick = async (source: Source) => {
    if (picking.current) return;
    const room = CLOUD_FILE_LIMITS.count - items.length;
    if (room <= 0) {
      setProblem(CLOUD_FILE_COUNT_ERROR);
      return;
    }
    picking.current = true;
    setPreparing(true);
    setProblem(undefined);
    let picked: PickedFile[] = [];
    try {
      // Give the Cloud attachment sheet time to close before iOS opens a system picker.
      if (Platform.OS === "ios") await new Promise((resolve) => setTimeout(resolve, 350));
      picked = source === "files" ? await pickDocuments({ multiple: true }) : await pickComposerImages(source, room);
      const next = [...items];
      const problems = new Set<string>();
      for (const file of picked) {
        if (next.length >= CLOUD_FILE_LIMITS.count) {
          problems.add(CLOUD_FILE_COUNT_ERROR);
          break;
        }
        try {
          const item = await prepareAttachment(next, file, source !== "files");
          const issue = cloudFileProblem([...next, item]);
          if (issue) problems.add(issue);
          else next.push(item);
        } catch (error) {
          problems.add(error instanceof Error ? error.message : "Could not read the file.");
        }
      }
      if (next.length > items.length) haptic("success");
      setItems(next);
      setProblem([...problems].join(" ") || undefined);
    } catch (error) {
      setProblem(shownError(error, "Could not pick an attachment."));
    } finally {
      for (const file of picked) discardCachedAttachment(file.uri);
      picking.current = false;
      setPreparing(false);
    }
  };
  return {
    items, preparing, problem, pick,
    remove: (id: string) => {
      setItems((current) => current.filter((item) => item.id !== id));
      setProblem(undefined);
    },
    clear: () => { setItems([]); setProblem(undefined); },
  };
}

async function prepareAttachment(current: readonly CloudAttachment[], picked: PickedFile, photo: boolean): Promise<CloudAttachment> {
  if (photo || (picked.mimeType && PHOTO_TYPES.has(picked.mimeType))) {
    const image = await prepareComposerImage(picked, {
      bytes: CLOUD_FILE_LIMITS.bytes,
      tooLarge: cloudFileTooLarge,
    });
    return { kind: "photo", ...image };
  }
  const name = picked.name ?? "File";
  const file = new File(picked.uri);
  const problem = cloudFileProblem([...current, { name, bytes: picked.size ?? file.size }]);
  if (problem) throw new Error(problem);
  const data = await file.bytes();
  return { kind: "file", id: newIdempotencyKey(), name, mediaType: picked.mimeType ?? "application/octet-stream", bytes: data.length, data };
}

type Attachments = ReturnType<typeof useCloudAttachments>;

export function CloudAttachmentTray({ attachments, disabled }: { attachments: Attachments; disabled?: boolean }) {
  const theme = useTheme();
  const locked = disabled || attachments.preparing;
  return <>
    <ImageTray images={attachments.items.filter((item) => item.kind === "photo")} preparing={false}
      problem={attachments.problem} onRemove={attachments.remove} disabled={locked} theme={theme} />
    <FileChips files={attachments.items.filter((item) => item.kind === "file")} onRemove={attachments.remove} disabled={locked} />
    {attachments.preparing ? <Footnote>Preparing attachments…</Footnote> : null}
  </>;
}

export function CloudAttachButton({ attachments, disabled, row }: { attachments: Attachments; disabled?: boolean; row?: boolean }) {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const locked = disabled || attachments.preparing;
  const show = () => { haptic("tap"); Keyboard.dismiss(); setOpen(true); };
  const options = [...attachFrom(theme), { value: "files" as const, label: "Files", leading: <Icon name="file" size={18} color={theme.foreground} /> }];
  return <>
    {row ? <Row label={LABEL} icon="plus" disabled={locked} onPress={show} /> :
      <ComposerPicker label={LABEL} disabled={locked} style={composerControls.target} onPress={show}>
        <Icon name="plus" size={18} color={theme.muted} />
      </ComposerPicker>}
    <Sheet visible={open} onClose={() => setOpen(false)}>
      <SheetTitle>{LABEL}</SheetTitle>
      {options.map(({ value, label, leading }) => <SheetRow key={value} label={label} leading={leading}
        onPress={() => { setOpen(false); if (!locked) void attachments.pick(value); }} />)}
    </Sheet>
  </>;
}
