import type { AiEntryView } from "@/ipc/types";
import { parseMessage } from "@/lib/ai/attachments";

const LISTS = ["mcp_tools", "skills"] as const;

/**
 * The messages whose list of a kind is the one their context starts with, not a change to show: the first
 * message, or the one after a summary. A summary that the turn went on from, or that starts with the list
 * itself, already gave the model that list, so a list after it is a change.
 */
export function startingLists(entries: readonly AiEntryView[]): Record<(typeof LISTS)[number], Set<string>> {
  const starting = { mcp_tools: new Set<string>(), skills: new Set<string>() };
  let open: readonly (typeof LISTS)[number][] = LISTS;
  for (const e of entries) {
    if (e.role === "tool") continue;
    if (e.role === "summary") {
      const { notes } = parseMessage(e.text);
      open = LISTS.filter((kind) => !notes.some((n) => n.kind === kind));
      continue;
    }
    if (e.role === "user") for (const kind of open) starting[kind].add(e.entry_id);
    open = [];
  }
  return starting;
}
