import { api } from "@/ipc/api";
import type { AiFileChange, AiFilePreview } from "@/ipc/types";
import { getSlot, patchSlot, slotOf, useAi } from "../store";
import { attachedTab, unlocked } from "./context";

/** The size limit spans the changes of every conversation. */
export function refreshAllFileChanges() {
  for (const s of Object.values(useAi.getState().slots))
    if (s.conversationId) void refreshFileChanges(s.conversationId);
}

export async function refreshFileChanges(convId: string) {
  try {
    const fileChanges = await api.ai_file_changes(convId);
    const target = slotOf(convId);
    // The lock cleared them meanwhile: they name servers and paths.
    if (unlocked() && target) patchSlot(target, { fileChanges });
  } catch {
    // Locked or deleted meanwhile; the next load reads them again.
  }
}

export async function fileChangeDiff(
  slotId: string,
  change: Pick<AiFileChange, "response_id" | "tool_call_id">,
): Promise<AiFilePreview | null> {
  const convId = getSlot(slotId).conversationId;
  if (!convId) return null;
  return api.ai_file_change_diff(convId, change.response_id, change.tool_call_id);
}

export function previewFileCall(slotId: string, callId: string, edited: string | null): Promise<AiFilePreview> {
  const convId = getSlot(slotId).conversationId;
  if (!convId) return Promise.reject(new Error("the conversation is not stored yet"));
  const target = attachedTab(slotId);
  const sessionId = target?.tab.status === "connected" ? target.tab.sessionId : null;
  return api.ai_file_preview(convId, callId, sessionId, edited);
}
