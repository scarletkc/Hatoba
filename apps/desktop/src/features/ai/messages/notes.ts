import type { MessageKey, Params } from "@/i18n";
import { modelName, type Note } from "@/lib/ai/attachments";
import { placeLabel } from "@/lib/ai/place";

type Tr = (key: MessageKey, params?: Params) => string;

export function noteLabel(t: Tr, note: Note, device = ""): string {
  switch (note.kind) {
    case "interrupted":
      return t("ai.note.interrupted");
    case "host_change":
      return t("ai.note.hostChange", {
        to: placeLabel(t, note.to, device),
        from: note.from ? placeLabel(t, note.from, device) : t("ai.history.hostGone"),
      });
    case "terminal_change":
      return t(note.to === "attached" ? "ai.note.terminalAttached" : "ai.note.terminalDetached");
    case "shell_change":
      return t("ai.note.shellChange", { to: note.to, from: note.from });
    case "model_change":
      return t("ai.note.modelChange", { to: modelName(note.to), from: modelName(note.from) });
    case "permission_mode":
      return t(
        note.mode === "bypass"
          ? "ai.note.permissionBypass"
          : note.mode === "auto"
            ? "ai.note.permissionAuto"
            : "ai.note.permissionManual",
      );
    case "memory":
      return t("ai.note.memory", { n: note.entries });
    case "file_revert":
      return t("ai.note.fileRevert", { path: note.path });
    case "terminal_state":
      return t("ai.note.screen", { n: note.lines });
    case "mcp_tools":
      return note.tools === 0 ? t("ai.note.mcpToolsNone") : t("ai.note.mcpTools", { n: note.tools });
    case "mcp_change": {
      const names = (list: string[]) => list.join(t("ai.note.mcpChange.separator"));
      if (note.unavailable.length === 0) return t("ai.note.mcpAvailable", { names: names(note.available) });
      if (note.available.length === 0) return t("ai.note.mcpUnavailable", { names: names(note.unavailable) });
      return t("ai.note.mcpChange", { available: names(note.available), unavailable: names(note.unavailable) });
    }
  }
}

export function noteTitle(t: Tr, note: Note, device = ""): string {
  if (note.kind !== "model_change") return noteLabel(t, note, device);
  return t("ai.note.modelChange", { to: note.to, from: note.from });
}
