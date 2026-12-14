import type { RelayFile } from "@nexus/kit/cloud-relay";
import type { ComposerImage } from "./chat-images";
import type { Pasted } from "./pasted-files";

export type CloudAttachment = ({ kind: "photo" } & ComposerImage) | {
  kind: "file";
  id: string;
  name: string;
  mediaType: string;
  bytes: number;
  data: RelayFile["bytes"];
};

const base64Of = (uri: string) => uri.slice(uri.indexOf(",") + 1);

/** Keep the chat's prepared images and files when Run on opens the Cloud form. */
export function cloudDraftAttachments(images: readonly ComposerImage[], files: readonly Pasted[]): CloudAttachment[] {
  return [
    ...images.map((image): CloudAttachment => ({ kind: "photo", ...image })),
    ...files.map(({ id, name, mediaType, bytes, data }): CloudAttachment => ({
      kind: "file", id, name, mediaType: mediaType ?? "text/markdown", bytes, data: base64Of(data),
    })),
  ];
}

export function cloudRelayFiles(attachments: readonly CloudAttachment[]): RelayFile[] {
  return attachments.map((item) => ({
    name: item.name,
    mimeType: item.mediaType,
    bytes: item.kind === "photo" ? base64Of(item.uri) : item.data,
  }));
}
