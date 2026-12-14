import type { CloudSessionFile, CloudSessionFiles } from "@nexus/kit";

export function sortedCloudFiles(list: CloudSessionFiles): CloudSessionFile[] {
  if (list.enabled === false || !Array.isArray(list.files)) return [];
  const time = (file: CloudSessionFile) => {
    const date = typeof file.createdAt === "string" ? file.createdAt.trim() : "";
    return (/^\d+$/.test(date) ? Number(date) : Date.parse(date)) || 0;
  };
  return list.files
    .filter((file) => typeof file?.id === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(file.id) && typeof file.path === "string" && file.path !== "")
    .sort((a, b) => time(b) - time(a) || (a.path < b.path ? -1 : Number(a.path > b.path)));
}

export function cloudFileSize(size = 0): string {
  if (!Number.isSafeInteger(size) || size < 0) size = 0;
  if (size < 1000) return `${size} B`;
  const units = ["KB", "MB", "GB"];
  let unit = 0;
  let value = size / 1000;
  while (value >= 1000 && unit < units.length - 1) {
    unit++;
    value /= 1000;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

export function cloudFileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1) || path;
}

export function cloudFileKind(file: CloudSessionFile): "image" | "pdf" | "file" {
  const mime = typeof file.contentType === "string" ? file.contentType.split(";")[0]?.trim().toLowerCase() : undefined;
  if (mime?.startsWith("image/")) return "image";
  if (mime === "application/pdf") return "pdf";
  if (!mime || mime === "application/octet-stream") {
    if (/\.pdf$/i.test(file.path)) return "pdf";
    if (/\.(avif|gif|heic|heif|jpe?g|png|webp)$/i.test(file.path)) return "image";
  }
  return "file";
}
