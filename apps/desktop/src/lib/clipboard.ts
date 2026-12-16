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

function copyWithTextarea(text: string) {
  const focused = document.activeElement;
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.style.position = "fixed";
  ta.style.opacity = "0";
  document.body.appendChild(ta);
  ta.select();
  const ok = document.execCommand("copy");
  ta.remove();
  // Selecting the textarea took focus from the terminal or field the copy came from.
  if (focused instanceof HTMLElement) focused.focus();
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
