import type { AiEntryView } from "@/ipc/types";
import { parseMessage } from "@/lib/ai/attachments";

/**
 * The messages whose lists of MCP tools and skills are the ones their context starts with, not a change to
 * show: the first message, or the one after a summary without a list, as 0.9.2 and older stored it. After a
 * summary with either list, or one that the turn went on from, a list is a change: such a summary leaves out
 * only a list that was empty.
 */
export function startingLists(entries: readonly AiEntryView[]): Set<string> {
  const starting = new Set<string>();
  let open = true;
  for (const e of entries) {
    if (e.role === "tool") continue;
    if (e.role === "summary") {
      open = !parseMessage(e.text).notes.some((n) => n.kind === "mcp_tools" || n.kind === "skills");
      continue;
    }
    if (open && e.role === "user") starting.add(e.entry_id);
    open = false;
  }
  return starting;
}
