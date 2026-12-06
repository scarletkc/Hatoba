import { isTauri } from "@/ipc/api";

export async function writeClipboard(text: string): Promise<void> {
  if (isTauri()) {
    const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
    await writeText(text);
    return;
  }
  await navigator.clipboard.writeText(text);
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
