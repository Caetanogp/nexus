import { CHAT_IMAGE_LIMITS } from "@nexus/kit";
import * as Clipboard from "expo-clipboard";
import { getDocumentAsync, type DocumentPickerOptions } from "expo-document-picker";
import { File, Paths } from "expo-file-system";
import { ImageManipulator, SaveFormat } from "expo-image-manipulator";
import * as ImagePicker from "expo-image-picker";
import { base64Bytes, dataUrl, SEND_SIDE, sendName, sendType, tooLarge, type ComposerImage } from "./chat-images";

export type AttachFrom = "photos" | "camera" | "paste";

let next = 0;

/** A file to prepare: picked, taken, or a paste written to the cache. */
export type PickedImage = { uri: string; name?: string | null; mimeType?: string | null };

/**
 * A file read and no longer needed: the picker's copy, the manipulator's output, a paste. Only files in the app's own
 * cache; nothing of an image stays on the device.
 */
export function discardCachedAttachment(uri: string) {
  try {
    const file = new File(uri);
    if (uri.startsWith(Paths.cache.uri) && file.exists) file.delete();
  } catch {
    // Left in the cache, which the system clears.
  }
}

/** A picked or pasted file as an image to send, or why not. */
export async function prepareComposerImage(
  file: PickedImage,
  limits = { bytes: CHAT_IMAGE_LIMITS.bytes, tooLarge },
): Promise<ComposerImage> {
  const mediaType = sendType(file.mimeType);
  const name = sendName(file.name, mediaType);
  next += 1;
  const id = `local-${Date.now()}-${next}`;
  if (mediaType === "image/gif") {
    const gif = new File(file.uri);
    if ((gif.size ?? 0) > limits.bytes) throw new Error(limits.tooLarge(name));
    const data = await gif.base64();
    return { id, name, mediaType, uri: dataUrl({ mediaType, data }), bytes: base64Bytes(data) };
  }
  // Decoded no larger than SEND_SIDE (never whole: a 24 MP photo is about 100 MB decoded), upright, and saved again
  // without its metadata.
  const image = await ImageManipulator.manipulate(file.uri, { maxWidth: SEND_SIDE, maxHeight: SEND_SIDE }).renderAsync();
  try {
    let type = mediaType;
    let saved = await image.saveAsync({ format: type === "image/png" ? SaveFormat.PNG : SaveFormat.JPEG, compress: 0.92, base64: true });
    discardCachedAttachment(saved.uri);
    if (type === "image/png" && base64Bytes(saved.base64 ?? "") > limits.bytes) {
      type = "image/jpeg";
      saved = await image.saveAsync({ format: SaveFormat.JPEG, compress: 0.85, base64: true });
      discardCachedAttachment(saved.uri);
    }
    const data = saved.base64 ?? "";
    const bytes = base64Bytes(data);
    if (!data) throw new Error(`${name} could not be read.`);
    if (bytes > limits.bytes) throw new Error(limits.tooLarge(name));
    return { id, name: type === mediaType ? name : sendName(name, type), mediaType: type, uri: dataUrl({ mediaType: type, data }), bytes, width: saved.width, height: saved.height };
  } finally {
    image.release();
  }
}

/** Files from `from`, at most `room` of them; none when the picker was cancelled. */
export async function pickComposerImages(from: AttachFrom, room: number): Promise<PickedImage[]> {
  if (from === "paste") {
    const image = await Clipboard.getImageAsync({ format: "png" });
    if (!image) throw new Error("There is no image to paste.");
    // Written to a file, so a paste is prepared as a picked image is.
    const pasted = new File(Paths.cache, `pasted-${Date.now()}.png`);
    pasted.writeSync(image.data.slice(image.data.indexOf(",") + 1), { encoding: "base64" });
    return [{ uri: pasted.uri, name: "Pasted image", mimeType: "image/png" }];
  }
  if (from === "camera" && !(await ImagePicker.requestCameraPermissionsAsync()).granted) {
    throw new Error("Nexus may not use the camera. Allow it in Settings.");
  }
  const options: ImagePicker.ImagePickerOptions = { mediaTypes: "images", quality: 1, exif: false };
  const picked =
    from === "camera"
      ? await ImagePicker.launchCameraAsync(options)
      : await ImagePicker.launchImageLibraryAsync({ ...options, allowsMultipleSelection: true, selectionLimit: room, orderedSelection: true });
  return picked.canceled ? [] : picked.assets.map((asset) => ({ uri: asset.uri, name: asset.fileName, mimeType: asset.mimeType }));
}

/** The app reads its own cache copy so the picker can close before a file is read. */
export async function pickDocuments(options: Pick<DocumentPickerOptions, "type" | "multiple">) {
  const picked = await getDocumentAsync({ ...options, copyToCacheDirectory: true });
  return picked.canceled ? [] : picked.assets;
}
