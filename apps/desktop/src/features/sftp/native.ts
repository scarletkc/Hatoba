import { baseName } from "@/lib/fileName";
import { pickOpenPath } from "@/lib/native";
import type { Platform } from "@/lib/platform";

export function pickProgram(platform: Platform): Promise<string | null> {
  return pickOpenPath({
    startIn: platform === "macos" ? "/Applications" : undefined,
    filter: platform === "windows" ? { name: "Programs", extensions: ["exe", "cmd", "bat"] } : undefined,
    demo:
      platform === "macos" ? "/Applications/Visual Studio Code.app" : "C:\\Program Files\\Microsoft VS Code\\Code.exe",
  });
}

export function programName(path: string): string {
  return baseName(path).replace(/\.(exe|cmd|bat|app)$/i, "");
}
