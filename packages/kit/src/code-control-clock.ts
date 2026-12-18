/**
 * Gateway's clock for phone control. A phone signs a command's expiry, and Gateway checks it by its own clock. Record
 * the offset between the two clocks on a Gateway answer with `serverTime` (`GET /v1/computers`), so a phone with a
 * skewed clock still seals an expiry that Gateway accepts.
 */

/** How far apart two clocks may be when one checks an expiry the other signed. Gateway allows the same. */
export const CLOCK_SKEW_MS = 30_000;

/** A Gateway answer that says Gateway's clock when it answered, in Unix milliseconds. */
export type ClockedAnswer = { serverTime?: number };

/** Gateway's clock minus this device's clock, per answer. Not a property: the wire type stays as the contract says. */
const offsets = new WeakMap<ClockedAnswer, number>();

/**
 * Records Gateway's clock offset for this answer, and returns the same object. Keep that object: a copy has no
 * offset, and `controlNow` then reads this device's clock. An answer without a valid `serverTime` records nothing.
 */
export function recordClockOffset<T extends ClockedAnswer>(answer: T, receivedAt = Date.now()): T {
  const { serverTime } = answer;
  if (typeof serverTime === "number" && Number.isSafeInteger(serverTime)) offsets.set(answer, serverTime - receivedAt);
  return answer;
}

/** Gateway's clock now, estimated from a recorded answer. This device's clock when nothing was recorded. */
export function controlNow(answer: ClockedAnswer | undefined, local = Date.now()): number {
  const offset = answer && offsets.get(answer);
  return offset === undefined ? local : local + offset;
}
