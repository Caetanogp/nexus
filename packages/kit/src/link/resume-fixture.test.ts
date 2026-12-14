import { existsSync, readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ACK_DELAY_MS, LinkError, LinkSession, type LinkTransport } from "./device-link";
import { type LinkHello, readHello } from "./protocol";

/**
 * The computer side's resume transcript (`resume-v1.fixture.json`, section 10.7): the plaintext messages of a first
 * link with numbers and acks, a drop with unacked messages both ways, a second link that resumes (both replays,
 * numbering going on), and a third whose resume fails. Replayed here through the phone's own `LinkSession`: each
 * computer message is delivered (unless `lost`), each phone message is what the session must send, in order.
 * Skipped while the file is absent.
 */
const FIXTURE = new URL("./resume-v1.fixture.json", import.meta.url);

type Step =
  | { link: number; from: "phone" | "computer"; message: Record<string, unknown>; lost?: boolean; replay?: boolean }
  | { link: number; drop: true };

/** A transport carrying the fixture's messages: what the phone sends is recorded; the computer's are delivered. */
function transport(hello: LinkHello) {
  const sent: Record<string, unknown>[] = [];
  let handler: ((message: Record<string, unknown>) => void) | undefined;
  let onEnd: ((error: LinkError) => void) | undefined;
  let open = true;
  const fake: LinkTransport & { sent: typeof sent; deliver(message: Record<string, unknown>): void; drop(): void } = {
    hello,
    get resumes() { return hello.features.includes("resume"); },
    get open() { return open; },
    send(value) { if (!open) throw new LinkError("closed"); sent.push(value as Record<string, unknown>); },
    listen(next) { handler = next; },
    onEnd(next) { onEnd = next; },
    probe: async () => open,
    close() { if (open) { open = false; onEnd?.(new LinkError("closed")); } },
    sent,
    deliver: (message) => handler?.(message),
    drop() { open = false; onEnd?.(new LinkError("dead")); },
  };
  return fake;
}

afterEach(() => {
  vi.useRealTimers();
});

describe.skipIf(!existsSync(FIXTURE))("the computer's resume fixture", () => {
  it("replays through the phone's session: numbers, acks, a resume with both replays, and a failed resume", async () => {
    vi.useFakeTimers();
    const steps = (JSON.parse(readFileSync(FIXTURE, "utf8")) as { steps: Step[] }).steps;
    const session = new LinkSession();
    const events: number[] = [];
    const states: string[] = [];
    const commands: Promise<unknown>[] = [];
    const expected = new Map<number, Record<string, unknown>[]>();
    const sentOn = new Map<number, ReturnType<typeof transport>>();
    let current: ReturnType<typeof transport> | undefined;
    let asked: Record<string, unknown> | undefined;

    for (const step of steps) {
      if ("drop" in step) {
        current?.drop();
        current = undefined;
        continue;
      }
      const { message } = step;
      if (step.from === "phone") {
        if (message.type === "auth") {
          asked = message;
          continue;
        }
        expected.set(step.link, [...expected.get(step.link) ?? [], message]);
        if (step.replay) continue; // The session re-sends it on its own when the link resumes.
        if (message.type === "ack") await vi.advanceTimersByTimeAsync(ACK_DELAY_MS);
        else if (message.type === "watch") session.watch(String(message.threadId), Number(message.after), { events: (batch) => events.push(...batch.map((event) => event.seq)) });
        else if (message.type === "command") {
          const sent = session.command({ id: String(message.id), threadId: String(message.threadId), action: message.action as object }, (state) => states.push(state));
          commands.push(sent.done);
        }
        continue;
      }
      if (message.type === "hello") {
        const hello = readHello(message);
        // The resume the phone asks for is the one the fixture's auth carries (link 2: the session it had, after 3).
        if (step.link === 2) expect(session.ticket()).toEqual((asked?.resume as object | undefined) ?? undefined);
        expect(asked?.features).toEqual(["resume"]);
        current = transport(hello);
        sentOn.set(step.link, current);
        session.attach(current);
        continue;
      }
      if (!step.lost) current?.deliver(message);
    }
    await vi.advanceTimersByTimeAsync(ACK_DELAY_MS);

    for (const [link, messages] of expected) {
      const actual = sentOn.get(link)!.sent;
      // The phone sends exactly the transcript's messages, in order (link 3 may also watch more sessions it follows).
      expect(actual.slice(0, messages.length)).toEqual(messages);
      if (link < 3) expect(actual).toHaveLength(messages.length);
    }
    // Nothing was seen of the drop: the event lost on link 1 came once on link 2, and the command completed.
    expect(events).toEqual([5, 6]);
    await expect(commands[0]).resolves.toEqual({ state: "completed" });
    expect(states).toEqual(["claimed", "completed"]);
  });
});
