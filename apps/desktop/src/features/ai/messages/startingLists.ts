import type { AiEntryView } from "@/ipc/types";
import { parseMessage, type Note } from "@/lib/ai/attachments";

const LISTED: Note["kind"][] = ["mcp_tools", "skills", "environment"];

/**
 * The messages whose lists of MCP tools and skills are the ones their context starts with, not a change to
 * show: the first message, or the one after a summary of 0.9.2 or older, which has no notes on what there is. After
 * another summary, or one that the turn went on from, a list is a change: such a summary leaves out only a
 * list that was empty.
 */
export function startingLists(entries: readonly AiEntryView[]): Set<string> {
  const starting = new Set<string>();
  let open = true;
  for (const e of entries) {
    if (e.role === "tool") continue;
    if (e.role === "summary") {
      open = !parseMessage(e.text).notes.some((n) => LISTED.includes(n.kind));
      continue;
    }
    if (open && e.role === "user") starting.add(e.entry_id);
    open = false;
  }
  return starting;
}

/**
 * The messages whose instructions and host notes are not known to be a change: nothing before them in the
 * context has an `environment` note, which 0.9.2 and older did not store and every context has since.
 */
export function startingSetup(entries: readonly AiEntryView[]): Set<string> {
  const starting = new Set<string>();
  let told = false;
  for (const e of entries) {
    if (e.role !== "user" && e.role !== "summary") continue;
    const tells = parseMessage(e.text).notes.some((n) => n.kind === "environment");
    if (e.role === "summary") told = tells;
    else if (!told) {
      starting.add(e.entry_id);
      told = tells;
    }
  }
  return starting;
}
