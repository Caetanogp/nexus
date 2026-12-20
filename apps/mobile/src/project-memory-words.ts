import type { MemoryConflict, MemoryConflictChoice } from "@nexus/kit";

/** Why a change waits for review, in the person's words. */
export function conflictLabel(conflict: MemoryConflict): string {
  switch (conflict.reason) {
    case "deleted":
      return "Someone deleted this note";
    case "changed":
      return "The note changed before your change reached it";
    case "forbidden":
      return "You cannot change this project's memory now";
    case "expired":
      return "This change waited too long to send";
    case "purged":
      return "The project's memory was cleared";
    case "invalid":
      return "Gateway did not accept this change";
  }
}

export const CHOICE_LABELS: Record<MemoryConflictChoice, string> = {
  discard: "Discard my change",
  "save-new": "Save as a new note",
  "apply-again": "Apply my change again",
};
