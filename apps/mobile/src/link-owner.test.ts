import { expect, it } from "vitest";
import { findLinkComputer, MAX_ASKED, type OwnerLinks } from "./link-owner";

type Listener = Parameters<OwnerLinks["watch"]>[3];

function fakeLinks(known: Record<string, { control: boolean }> = {}) {
  const held = new Map<string, number>();
  const watches: { computerId: string; after: number; listener: Listener; ended: boolean }[] = [];
  const links: OwnerLinks = {
    acquire: (computerId) => {
      held.set(computerId, (held.get(computerId) ?? 0) + 1);
      return () => held.set(computerId, held.get(computerId)! - 1);
    },
    watch: (computerId, _threadId, after, listener) => {
      const entry = { computerId, after, listener, ended: false };
      watches.push(entry);
      // A computer whose control state the link already holds answers before the watch returns.
      if (known[computerId]?.control) listener.control?.({ threadId: "t1", enabled: true });
      return () => { entry.ended = true; };
    },
  };
  const released = () => [...held.values()].every((count) => count === 0);
  return { links, watches, released };
}

it("finds the computer that answers the watch, and ends every other ask", () => {
  const fake = fakeLinks();
  const found: string[] = [];
  findLinkComputer(fake.links, ["c1", "c2", "c3"], "t1", (id) => found.push(id));
  expect(fake.watches.map((watch) => watch.after)).toEqual(Array(3).fill(Number.MAX_SAFE_INTEGER));
  fake.watches[0]!.listener.error?.("unknown_thread", "No such session.");
  fake.watches[1]!.listener.control?.({ threadId: "t1", enabled: false });
  fake.watches[2]!.listener.control?.({ threadId: "t1", enabled: true });
  expect(found).toEqual(["c2"]);
  expect(fake.watches.every((watch) => watch.ended)).toBe(true);
  expect(fake.released()).toBe(true);
});

it("finds nothing when every computer says it runs no such session", () => {
  const fake = fakeLinks();
  const found: string[] = [];
  findLinkComputer(fake.links, ["c1", "c2"], "t1", (id) => found.push(id));
  for (const watch of fake.watches) watch.listener.error?.("unknown_thread", "No such session.");
  expect(found).toEqual([]);
  expect(fake.released()).toBe(true);
});

it("stops at an answer that comes before the watch returns, and asks no further computer", () => {
  const fake = fakeLinks({ c1: { control: true } });
  const found: string[] = [];
  findLinkComputer(fake.links, ["c1", "c2"], "t1", (id) => found.push(id));
  expect(found).toEqual(["c1"]);
  expect(fake.watches).toHaveLength(1);
  expect(fake.watches[0]!.ended).toBe(true);
  expect(fake.released()).toBe(true);
});

it("ends every ask on stop, and asks at most a few computers", () => {
  const fake = fakeLinks();
  const ids = Array.from({ length: MAX_ASKED + 2 }, (_, i) => `c${i}`);
  const stop = findLinkComputer(fake.links, ids, "t1", () => { throw new Error("nothing answered"); });
  expect(fake.watches).toHaveLength(MAX_ASKED);
  stop();
  expect(fake.watches.every((watch) => watch.ended)).toBe(true);
  expect(fake.released()).toBe(true);
  fake.watches[0]!.listener.control?.({ threadId: "t1", enabled: true });
});
