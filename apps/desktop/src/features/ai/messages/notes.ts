import type { MessageKey, Params } from "@/i18n";
import { modelName, NO_INSTRUCTIONS, type Note } from "@/lib/ai/attachments";
import { placeLabel } from "@/lib/ai/place";

type Tr = (key: MessageKey, params?: Params) => string;

/**
 * The notes a message shows without being asked, so not the environment. The instructions and the host's notes
 * show where they change (`startsSetup`), and not the host's notes that come with another host, which has its own
 * note.
 */
export function shownNotes(notes: readonly Note[], startsSetup: boolean): Note[] {
  const moved = notes.some((n) => n.kind === "host_change" || n.kind === "terminal_change");
  return notes.filter(
    (n) =>
      n.kind !== "environment" &&
      !(n.kind === "user_instructions" && startsSetup) &&
      !(n.kind === "host_notes" && (startsSetup || moved)),
  );
}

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
    case "skills":
      return note.count === 0 ? t("ai.note.skillsNone") : t("ai.note.skills", { n: note.count });
    case "environment":
      return "";
    case "user_instructions":
      return t(note.body === NO_INSTRUCTIONS ? "ai.note.instructionsNone" : "ai.note.instructions");
    case "host_notes":
      return note.host === undefined
        ? t("ai.note.hostNotesNone")
        : t("ai.note.hostNotes", { host: placeLabel(t, note.host, device) });
  }
}

export function noteTitle(t: Tr, note: Note, device = ""): string {
  if (note.kind !== "model_change") return noteLabel(t, note, device);
  return t("ai.note.modelChange", { to: note.to, from: note.from });
}
