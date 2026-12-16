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

export async function readClipboard(): Promise<string> {
  if (isTauri()) {
    const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
    return (await readText()) ?? "";
  }
  return navigator.clipboard.readText();
}

/** Only http(s) links are ever opened. */
export async function openExternal(uri: string): Promise<void> {
  if (!/^https?:\/\//i.test(uri)) return;
  if (isTauri()) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(uri);
    return;
  }
  window.open(uri, "_blank", "noopener,noreferrer");
}
