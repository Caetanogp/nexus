import { parseMarkdownBlocks, parseMarkdownInline, type MarkdownInline, type MarkdownList } from "@nexus/kit";

/**
 * What voice mode says, as the desktop's `voice/spoken.rs` words it: an answer's Markdown as plain sentences, and one
 * short human line for a failed ask. The voice never reads Markdown, code, a URL, a raw error or a command. A refusal's
 * line is `REFUSED` (`voice.ts`), with its reason in the phone's words (`refusalWords`, `plan.ts`).
 */

/** Where the answer shows, which the voice names for what it does not read out. */
const PLACE = "thread";

/** Where a failed ask's detail is: in the thread, never in the caption. */
export const DETAILS = "The details are in the thread.";

/** The ask failed: the network, the agent service, or a stream cut short. */
export const ASK_FAILED = `I couldn't get an answer. ${DETAILS}`;

/** A bare URL as the voice says it: its host, never the whole address. */
function hostOf(url: string): string {
  const host = /^[a-z]+:\/\/([^/?#:]+)/i.exec(url)?.[1];
  return (host ?? "the link").replace(/^www\./i, "");
}

function inline(parts: MarkdownInline[]): string {
  return parts
    .map((part): string => {
      switch (part.kind) {
        case "text":
        case "code":
        case "math":
          return part.text;
        case "strong":
        case "em":
        case "strike":
          return inline(part.children);
        case "link":
          return part.bare ? hostOf(part.href) : inline(parseMarkdownInline(part.label));
        case "image":
          return part.alt;
        // A citation's mark is not read out.
        case "cite":
          return "";
        default: {
          const exhaustive: never = part;
          return exhaustive;
        }
      }
    })
    .join("");
}

const words = (source: string) => inline(parseMarkdownInline(source)).replace(/\s+/g, " ").trim();

/** A sentence ends with its mark: one is added when it has none. */
export function sentence(text: string): string {
  const trimmed = text.trim();
  return !trimmed || /[.!?:;…]$/.test(trimmed) ? trimmed : `${trimmed}.`;
}

function list(block: MarkdownList): string[] {
  return block.items.flatMap((item) => [sentence(words(item.text)), ...(item.children ? list(item.children) : [])]);
}

/**
 * An answer's Markdown as words to say: prose and list items as sentences, a link by its label, inline code as its
 * text without its marks. A code block, a formula and a table are not read out; the voice says where they are.
 */
export function spokenText(source: string): string {
  return parseMarkdownBlocks(source)
    .flatMap((block): string[] => {
      switch (block.kind) {
        case "heading":
        case "paragraph":
          return [sentence(words(block.text))];
        case "quote":
          return [spokenText(block.text)];
        case "list":
          return list(block);
        case "code":
          return [`The code is in the ${PLACE}.`];
        case "math":
          return [`The formula is in the ${PLACE}.`];
        case "table":
          return [`The table is in the ${PLACE}.`];
        case "rule":
          return [];
        default: {
          const exhaustive: never = block;
          return exhaustive;
        }
      }
    })
    .filter(Boolean)
    .join(" ");
}
