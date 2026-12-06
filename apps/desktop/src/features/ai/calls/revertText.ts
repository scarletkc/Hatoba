import type { MessageKey, Params } from "@/i18n";
import type { AiRevertFailure } from "@/ipc/types";

type Tr = (key: MessageKey, params?: Params) => string;

const FAILURES: Record<AiRevertFailure, MessageKey> = {
  disconnected: "ai.revert.failed.disconnected",
  other_server: "ai.revert.failed.otherServer",
  permission_denied: "ai.revert.failed.permissionDenied",
  not_text: "ai.revert.failed.notText",
  symbolic_link: "ai.revert.failed.symbolicLink",
  timed_out: "ai.revert.failed.timedOut",
  unfinished: "ai.revert.failed.unfinished",
  failed: "ai.revert.failed.failed",
};

export function revertFailure(t: Tr, reason: AiRevertFailure, detail: string | null): string {
  return t(FAILURES[reason], { server: detail === null ? "" : serverLabel(t, detail) });
}

export function serverLabel(t: Tr, server: string): string {
  if (server === "local") return t("terminal.local.thisComputer");
  if (server.startsWith("wsl:")) return `${t("terminal.local.thisComputer")} · ${server.slice(4)}`;
  return server;
}
