/** Longer than macOS takes to hand one press to the menu bar after the page, or the other way. */
const ECHO_MS = 500;

let last: { action: string; source: "key" | "menu"; at: number } | null = null;

/**
 * Whether a menu bar item or one of Hatoba's keys is the second delivery of one press: on macOS the
 * same press may reach the page's key handling and the menu bar item that shows the key. The
 * second one is skipped, whichever comes first.
 */
export function isEcho(action: string, source: "key" | "menu", now = performance.now()): boolean {
  const echo = last !== null && last.action === action && last.source !== source && now - last.at < ECHO_MS;
  last = echo ? null : { action, source, at: now };
  return echo;
}
