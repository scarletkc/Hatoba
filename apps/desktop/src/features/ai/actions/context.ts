import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { tabHostId, useTabs, type SessionTab } from "@/app/tabs";
import { getSession, type LiveSession } from "@/session/session";
import { t, type MessageKey, type Params } from "@/i18n";
import { toAppError } from "@/ipc/api";
import type { AiEffort, AiModelRef, AiTurnContext } from "@/ipc/types";
import { chosenEffort } from "@/lib/ai/effort";
import { conversationModel } from "@/lib/ai/models";
import { getSlot, HOME_SLOT, sendsScreen, slotMode, tabOf, useAi } from "../store";
import type { RequestError } from "../turn";
import { screenNote } from "../terminal/terminalText";

export function aiErrorMessage(e: unknown, tr: (key: MessageKey, params?: Params) => string = t): string {
  return errorMessage(tr, e);
}

/** The provider's own message goes as it is; any other failure in the user's language. */
export function requestError(e: unknown, contextStart: string | null): RequestError {
  const err = toAppError(e);
  const message = err.code === "ai" ? err.detail : aiErrorMessage(err);
  return { status: err.http_status, message, cause: err.ai_cause ?? "other", contextStart };
}

export function attachedTab(slotId: string): { tab: SessionTab; session: LiveSession | undefined } | null {
  const tabId = tabOf(slotId);
  if (tabId === HOME_SLOT) return null;
  const tab = useTabs.getState().tabs.find((x) => x.id === tabId);
  return tab ? { tab, session: getSession(tab.id) } : null;
}

export function slotModel(slotId: string): AiModelRef | null {
  const slot = getSlot(slotId);
  const { providers, settings } = useAi.getState().catalog;
  return conversationModel(slot.entries, providers, settings, slot.model);
}

export function slotEffort(slotId: string): AiEffort | null {
  const slot = getSlot(slotId);
  return chosenEffort(slot.effort, slot.conversationId, slot.conversation, useAi.getState().catalog.settings);
}

export function turnContext(slotId: string): AiTurnContext | null {
  const model = slotModel(slotId);
  if (!model) return null;
  const attached = attachedTab(slotId);
  const connected = !!attached && attached.tab.status === "connected";
  const slot = getSlot(slotId);
  const term = connected && sendsScreen(slot, useAi.getState().catalog.settings) ? attached.session?.term : undefined;
  const conversation = slot.conversation;
  return {
    provider_id: model.provider_id,
    model_id: model.model_id,
    effort: slotEffort(slotId),
    host_id: attached ? tabHostId(attached.tab) : (conversation?.host_id ?? null),
    target: attached ? attached.tab.target : (conversation?.quick_target ?? null),
    local: attached
      ? localOf(attached.tab)
      : conversation?.local
        ? { device: conversation.local, shell: null, kind: null }
        : null,
    tab: !!attached,
    device: attached?.tab.telnet ? "telnet" : attached?.tab.serial ? "serial" : null,
    session_id: connected ? (attached.tab.sessionId ?? null) : null,
    disabled_mcp_servers: slot.mcpOff,
    permission_mode: slotMode(slot),
    screen: term ? screenNote(term.buffer.active, term.rows) : null,
  };
}

function localOf(tab: SessionTab): AiTurnContext["local"] {
  if (!tab.local) return null;
  return { device: useApp.getState().info.device_name, shell: tab.local.name, kind: tab.local.kind };
}

/** The vault is unlocked: what a command returned may go into the store. */
export function unlocked(): boolean {
  return useApp.getState().phase === "unlocked";
}
