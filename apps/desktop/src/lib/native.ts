import { isTauri } from "@/ipc/api";

export interface FileFilter {
  name: string;
  extensions: string[];
}

/**
 * In a plain browser there is no dialog, so the suggested name is returned (the mock backend
 * turns it into a download).
 */
export async function pickSavePath(defaultName: string, filter?: FileFilter): Promise<string | null> {
  if (!isTauri()) return defaultName;
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({ defaultPath: defaultName, filters: filter && [filter] });
}

/**
 * In a plain browser there is no dialog, so `demo` or a made-up path is returned (the mock backend
 * does not read it).
 */
export async function pickOpenPath(options: {
  title?: string;
  directory?: boolean;
  filter?: FileFilter;
  startIn?: string;
  demo?: string;
}): Promise<string | null> {
  if (!isTauri())
    return (
      options.demo ?? (options.directory ? "/demo/folder" : `/demo/export.${options.filter?.extensions[0] ?? "txt"}`)
    );
  const { open } = await import("@tauri-apps/plugin-dialog");
  return open({
    title: options.title,
    multiple: false,
    directory: !!options.directory,
    defaultPath: options.startIn,
    filters: options.filter && [options.filter],
  });
}

/** In a plain browser, only the files' names. */
export async function pickOpenPaths(): Promise<string[]> {
  if (!isTauri()) return (await pickPageFiles({ multiple: true })).map((f) => f.name);
  const { open } = await import("@tauri-apps/plugin-dialog");
  return (await open({ multiple: true, directory: false })) ?? [];
}

/** The page's own picker, which gives the files' contents but not their paths. */
export function pickPageFiles(options: { multiple?: boolean; accept?: string } = {}): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = !!options.multiple;
    input.accept = options.accept ?? "";
    // In the page while its picker is open: WebKit may collect an input that is in no document, and its files with it.
    input.hidden = true;
    const done = (files: File[]) => {
      input.remove();
      resolve(files);
    };
    input.onchange = () => done(Array.from(input.files ?? []));
    input.oncancel = () => done([]);
    document.body.append(input);
    input.click();
  });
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
