import { isTauri } from "@/ipc/api";

export async function copyText(text: string): Promise<void> {
  if (isTauri()) {
    const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
    await writeText(text);
    return;
  }
  await navigator.clipboard.writeText(text);
}

/**
 * In a plain browser there is no dialog, so the suggested name is returned (the mock backend
 * turns it into a download).
 */
export async function pickSavePath(
  defaultName: string,
  filter: { name: string; extension: string },
): Promise<string | null> {
  if (!isTauri()) return defaultName;
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({ defaultPath: defaultName, filters: [{ name: filter.name, extensions: [filter.extension] }] });
}

/**
 * In a plain browser there is no dialog, so a made-up path is returned (the mock backend does
 * not read it).
 */
export async function pickOpenPath(options: {
  title?: string;
  directory?: boolean;
  filter?: { name: string; extensions: string[] };
}): Promise<string | null> {
  if (!isTauri()) return options.directory ? "/demo/folder" : `/demo/export.${options.filter?.extensions[0] ?? "txt"}`;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const path = await open({
    title: options.title,
    multiple: false,
    directory: !!options.directory,
    filters: options.filter ? [options.filter] : undefined,
  });
  return typeof path === "string" ? path : null;
}

/**
 * Mica takes its tint from it. Tauri also sets the page's prefers-color-scheme to the window's
 * theme, so `null` keeps it following the system.
 */
export async function setWindowTheme(theme: "light" | "dark" | null): Promise<void> {
  if (!isTauri()) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  await getCurrentWindow()
    .setTheme(theme)
    .catch(() => {});
}

/**
 * Hidden to the tray or minimized, the window does not have the focus. A plain browser asks
 * the page.
 */
export async function windowFocused(): Promise<boolean> {
  if (!isTauri()) return document.hasFocus();
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow()
    .isFocused()
    .catch(() => true);
}
