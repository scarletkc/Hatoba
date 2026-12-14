import { isTauri } from "@/ipc/api";
import type { Platform } from "@/lib/platform";

export async function pickUploadFiles(): Promise<string[]> {
  if (isTauri()) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: true, directory: false });
    return picked == null ? [] : Array.isArray(picked) ? picked : [picked];
  }
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.onchange = () => resolve(Array.from(input.files ?? [], (f) => f.name));
    input.oncancel = () => resolve([]);
    input.click();
  });
}

export async function pickSavePath(fileName: string): Promise<string | null> {
  if (isTauri()) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    return save({ defaultPath: fileName });
  }
  return fileName;
}

export async function pickDownloadFolder(): Promise<string | null> {
  if (isTauri()) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ directory: true, multiple: false });
    return typeof picked === "string" ? picked : null;
  }
  return "Downloads";
}

export async function pickProgram(platform: Platform): Promise<string | null> {
  if (!isTauri())
    return platform === "macos"
      ? "/Applications/Visual Studio Code.app"
      : "C:\\Program Files\\Microsoft VS Code\\Code.exe";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({
    multiple: false,
    directory: false,
    defaultPath: platform === "macos" ? "/Applications" : undefined,
    filters: platform === "windows" ? [{ name: "Programs", extensions: ["exe", "cmd", "bat"] }] : undefined,
  });
  return typeof picked === "string" ? picked : null;
}

export function programName(path: string): string {
  const name = path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  return name.replace(/\.(exe|cmd|bat|app)$/i, "");
}
