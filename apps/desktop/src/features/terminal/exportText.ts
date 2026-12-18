import type { Terminal } from "@xterm/xterm";
import { toast } from "@hatoba/ui";
import { errorMessage } from "@/app/errors";
import { readBuffer, type BufferLike } from "@/features/ai/terminal/terminalText";
import { t } from "@/i18n";
import { api } from "@/ipc/api";
import { dateStamp, safeFileName, timeStamp } from "@/lib/fileName";
import { pickSavePath } from "@/lib/native";

/** The scrollback, which a full-screen program such as vim covers, then that program's screen. */
export function terminalText(term: Pick<Terminal, "buffer" | "rows">): string {
  const { normal, active } = term.buffer;
  const buffers: BufferLike[] = active.type === "alternate" ? [normal, active] : [normal];
  const texts = buffers.map((b) => readBuffer(b, term.rows, Infinity).text).filter(Boolean);
  return [...texts, ""].join("\n");
}

export async function exportTerminalText(term: Terminal, title: string) {
  // Read before the dialog, as output goes on behind it.
  const text = terminalText(term);
  const now = new Date();
  const name = `${safeFileName(title, "terminal")}-${dateStamp(now)}-${timeStamp(now)}.txt`;
  try {
    const path = await pickSavePath(name, { name: "Text", extensions: ["txt", "log"] });
    if (!path) return;
    await api.save_text_file(path, text);
    toast(t("terminal.export.done"), "success");
  } catch (e) {
    toast(errorMessage(t, e), "error");
  }
}
