import { toast } from "@hatoba/ui";
import { hostById, telnetHostById, useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { t } from "@/i18n";
import type { LocalShellView, QuickTarget } from "@/ipc/types";
import { collectCredentials, NO_CREDENTIALS } from "./credentials";
import { endTabEdits } from "./edits";
import { startSessionListeners } from "./listeners";
import { loadLocalShells, preferredShell, shellName } from "./localShells";
import { askUsername } from "./prompts";
import { formatTarget, formatTelnetTarget, savedHostFor } from "./quickConnect";
import { ensureSession, getSession } from "./session";

export { collectCredentials };

export async function connectHost(hostId: string): Promise<void> {
  startSessionListeners();
  const host = hostById(hostId);
  if (!host) {
    toast(t("terminal.hostMissing"), "error");
    return;
  }
  const creds = await collectCredentials(host);
  if (!creds) return;
  const tabId = useTabs.getState().openSession({ hostId, target: null }, host.name);
  const session = ensureSession(tabId);
  // The view connects as soon as it has measured the terminal size.
  session?.setCredentials(creds);
}

/** Without a user name, log in as the local user, as ssh does; ask only when that is unknown. */
export async function connectTarget(typed: { address: string; port: number; username: string | null }): Promise<void> {
  startSessionListeners();
  const username =
    typed.username ?? (useApp.getState().info.local_user || (await askUsername(formatTarget(typed)))?.trim());
  if (!username) return;
  const target: QuickTarget = { address: typed.address, port: typed.port, username };
  useTabs.getState().openSession({ hostId: null, target }, `${username}@${target.address}`);
}

export function connectTelnetHost(hostId: string): void {
  startSessionListeners();
  const host = telnetHostById(hostId);
  if (!host) {
    toast(t("terminal.hostMissing"), "error");
    return;
  }
  useTabs.getState().openSession({ hostId: null, target: null, telnet: { hostId } }, host.name);
}

export function connectTelnetTarget(address: string, port: number): void {
  startSessionListeners();
  const telnet = { hostId: null, address, port };
  useTabs.getState().openSession({ hostId: null, target: null, telnet }, formatTelnetTarget(telnet));
}

export async function openLocalTerminal(shell?: LocalShellView): Promise<void> {
  startSessionListeners();
  let chosen = shell;
  if (!chosen) {
    try {
      chosen = preferredShell(await loadLocalShells(), useApp.getState().prefs.local_shell);
    } catch (e) {
      toast(errorMessage(t, e), "error");
      return;
    }
  }
  if (!chosen) {
    toast(t("terminal.local.noShell"), "error");
    return;
  }
  const local = { id: chosen.id, name: chosen.name, kind: chosen.kind };
  useTabs.getState().openSession({ hostId: null, target: null, local }, shellName(local, t));
}

export async function reconnectSession(tabId: string): Promise<void> {
  const session = getSession(tabId);
  if (!session || session.status === "connecting") return;
  // A quick connection saved as a host since (Save as Host) reconnects as that host.
  if (session.local || session.telnet) {
    await session.reconnect(async () => NO_CREDENTIALS);
    return;
  }
  const saved = session.target ? savedHostFor(useVaultData.getState().hosts, session.target) : undefined;
  if (saved) session.adoptHost(saved);
  const host = hostById(session.hostId);
  await session.reconnect(async () => (host ? collectCredentials(host, tabId) : NO_CREDENTIALS));
}

/**
 * Editing its files ends first, after asking about saves that did not upload; cancelling that keeps
 * the tab.
 */
export async function closeSessionTab(tabId: string): Promise<void> {
  const session = getSession(tabId);
  if (!(await endTabEdits(tabId, session?.status === "connected"))) return;
  useTabs.getState().closeTab(tabId);
  await session?.dispose();
}

export function editSessionHost(hostId: string | null) {
  const telnet = telnetHostById(hostId);
  if (telnet) {
    useApp.getState().navigate({ kind: "telnet-edit", hostId: telnet.id, groupId: telnet.group_id, back: null });
    useTabs.getState().activate("home");
    return;
  }
  const host = hostById(hostId);
  if (!host) return;
  useApp.getState().navigate({ kind: "host-edit", hostId: host.id, groupId: host.group_id, back: null });
  useTabs.getState().activate("home");
}

export function saveTargetAsHost(target: QuickTarget) {
  useApp.getState().navigate({ kind: "host-edit", hostId: null, groupId: null, back: null, prefill: target });
  useTabs.getState().activate("home");
}
