import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { t, type MessageKey, type Params } from "@/i18n";
import { api } from "@/ipc/api";
import type { NotificationInput } from "@/ipc/types";
import { windowFocused } from "@/lib/native";
import { getSlot, HOME_SLOT, tabOf } from "./store";

export type AiNotice = "done" | "failed" | "approval";

const BODIES: Record<AiNotice, MessageKey> = {
  done: "ai.notify.done",
  failed: "ai.notify.failed",
  approval: "ai.notify.approval",
};

export interface NoticeContext {
  enabled: boolean;
  focused: boolean;
  tab: string;
  tabTitle: string | null;
  conversationId: string | null;
  conversationTitle: string;
}

export function aiNotification(
  notice: AiNotice,
  ctx: NoticeContext,
  tr: (key: MessageKey, params?: Params) => string = t,
): NotificationInput | null {
  if (!ctx.enabled || ctx.focused) return null;
  return {
    title: ctx.tabTitle ?? tr("ai.title"),
    body: tr(BODIES[notice], { title: ctx.conversationTitle || tr("ai.untitled") }),
    target: { tab: ctx.tab, conversation_id: ctx.conversationId, host_id: null },
  };
}

export async function notifyAi(slotId: string, notice: AiNotice) {
  // Read before asking for the focus, which the slot's conversation may leave meanwhile.
  const { conversationId, conversation } = getSlot(slotId);
  const tab = tabOf(slotId);
  const tabTitle = tab === HOME_SLOT ? null : (useTabs.getState().tabs.find((x) => x.id === tab)?.title ?? null);
  const enabled = useApp.getState().prefs.ai_notifications;
  const focused = enabled ? await windowFocused() : true;
  const notification = aiNotification(notice, {
    enabled,
    focused,
    tab,
    tabTitle,
    conversationId,
    conversationTitle: conversation?.title ?? "",
  });
  if (notification) await api.notification_show(notification).catch(() => {});
}
