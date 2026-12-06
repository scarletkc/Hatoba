import type { LocalShell } from "@/app/tabs";
import type { MessageKey } from "@/i18n";
import { api } from "@/ipc/api";
import type { LocalShellView } from "@/ipc/types";

const NAMES: Record<string, MessageKey> = {
  pwsh: "terminal.shell.pwsh",
  powershell: "terminal.shell.powershell",
  cmd: "terminal.shell.cmd",
  "git-bash": "terminal.shell.gitBash",
};

export function shellName(shell: Pick<LocalShell, "id" | "name">, t: (key: MessageKey) => string): string {
  const key = NAMES[shell.id];
  return key ? t(key) : shell.name;
}

export function loadLocalShells(): Promise<LocalShellView[]> {
  return api.local_shells();
}

export function preferredShell(shells: LocalShellView[], preferred: string | null): LocalShellView | undefined {
  return shells.find((s) => s.id === preferred) ?? shells.find((s) => s.default) ?? shells[0];
}
