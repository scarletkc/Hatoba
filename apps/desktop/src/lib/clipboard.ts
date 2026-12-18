import { withoutFocusEvents } from "@hatoba/ui";
import { isTauri } from "@/ipc/api";

export async function writeClipboard(text: string): Promise<void> {
  if (isTauri()) {
    const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
    await writeText(text);
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // The browser build (`pnpm dev`, the website demo) can be denied the Clipboard API or run in an
    // insecure context, where a selected textarea and `execCommand("copy")` still work.
    copyWithTextarea(text);
  }
}

/**
 * Selecting the textarea takes the focus from the field or terminal the copy came from, which must not
 * hear it: a field that commits or rewrites itself when it loses the focus would change.
 */
function copyWithTextarea(text: string) {
  const focused = document.activeElement;
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.style.position = "fixed";
  ta.style.opacity = "0";
  const ok = withoutFocusEvents(() => {
    document.body.appendChild(ta);
    try {
      ta.select();
      return document.execCommand("copy");
    } finally {
      ta.remove();
      if (focused instanceof HTMLElement) focused.focus({ preventScroll: true });
    }
  });
  if (!ok) throw new Error("clipboard unavailable");
}

/**
 * The plugin rejects with only the message of its clipboard library (arboard), so this text is all that tells a
 * clipboard without text (empty, or an image or files) from one that can't be read.
 */
const NO_TEXT = "The clipboard contents were not available in the requested format";

/** The clipboard's text, or "" when it holds none. */
export async function readClipboard(): Promise<string> {
  if (isTauri()) {
    const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
    try {
      return await readText();
    } catch (err) {
      if (String(err).includes(NO_TEXT)) return "";
      throw err;
    }
  }
  return navigator.clipboard.readText();
}
