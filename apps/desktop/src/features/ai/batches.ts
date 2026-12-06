/**
 * Batches run in order, so a call never overtakes an earlier one that changes something, and Rust stores the
 * results in the order of the calls, whichever finishes first.
 */

export const MAX_CONCURRENT_CALLS = 10;

/**
 * OpenSSH allows 10 sessions on a connection by default (`MaxSessions`), and the shell, the resource usage
 * readout and SFTP may hold some.
 */
export const MAX_CONCURRENT_CHANNELS = 4;

/**
 * Most `web_search` calls of a tab's conversations that run at once: search APIs limit how many requests come a
 * second (Brave's free plan allows one), and searches sent together would be turned away together, then sent again
 * together.
 */
export const MAX_CONCURRENT_SEARCHES = 1;

export type CallLimit = "channel" | "search";

const LIMITS: Record<CallLimit, number> = { channel: MAX_CONCURRENT_CHANNELS, search: MAX_CONCURRENT_SEARCHES };

/**
 * The tab's conversations, also those in its background, run their tools on its one SSH connection, so every
 * batch and every call that runs alone takes room from the same {@link CallRoom}.
 */
export class CallRoom {
  private readonly held: Record<CallLimit, number> = { channel: 0, search: 0 };
  private woken: () => void = () => {};
  change: Promise<void>;

  constructor() {
    this.change = this.next();
  }

  private next(): Promise<void> {
    return new Promise((resolve) => (this.woken = resolve));
  }

  full(limit: CallLimit): boolean {
    return this.held[limit] >= LIMITS[limit];
  }

  take(limit: CallLimit): () => void {
    this.held[limit]++;
    let holds = true;
    return () => {
      if (!holds) return;
      holds = false;
      this.held[limit]--;
      this.wake();
    };
  }

  async enter(limit: CallLimit, waits: () => boolean): Promise<(() => void) | null> {
    while (this.full(limit) && waits()) await this.change;
    return waits() ? this.take(limit) : null;
  }

  wake() {
    const woken = this.woken;
    this.change = this.next();
    woken();
  }
}

export function nextBatch<T>(calls: readonly T[], joins: (call: T) => boolean): T[] {
  const end = calls.findIndex((c) => !joins(c));
  return calls.slice(0, end < 0 ? calls.length : Math.max(end, 1));
}

export function toolBatches<T>(calls: readonly T[], joins: (call: T) => boolean): T[][] {
  const batches: T[][] = [];
  for (let rest = calls; rest.length > 0;) {
    const batch = nextBatch(rest, joins);
    batches.push(batch);
    rest = rest.slice(batch.length);
  }
  return batches;
}

/**
 * A call holds its room until it settles or calls the `release` it is given, as it does once its tool ended
 * while its result waits for an earlier call's. A call starts only after every earlier one has, so a call
 * that waits for an earlier one's result to be stored never holds the room that one needs.
 */
export async function runConcurrently<T>(
  calls: readonly T[],
  limitOf: (call: T) => CallLimit | null,
  run: (call: T, release: () => void) => Promise<void>,
  starts: (call: T) => boolean,
  room: CallRoom = new CallRoom(),
): Promise<number> {
  const running = new Set<Promise<void>>();
  let started = 0;
  let changed!: () => void;
  let change = new Promise<void>((resolve) => (changed = resolve));
  const notify = () => {
    changed();
    change = new Promise<void>((resolve) => (changed = resolve));
  };
  for (const call of calls) {
    const limit = limitOf(call);
    while ((running.size >= MAX_CONCURRENT_CALLS || (limit && room.full(limit))) && starts(call))
      await Promise.race([change, room.change]);
    if (!starts(call)) break;
    started++;
    const release = limit ? room.take(limit) : () => {};
    const done: Promise<void> = run(call, release)
      .catch(() => {})
      .finally(() => {
        running.delete(done);
        release();
        notify();
      });
    running.add(done);
  }
  await Promise.all(running);
  return started;
}
