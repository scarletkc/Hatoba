import { toast } from "@hatoba/ui";
import { useVaultData } from "@/app/data";
import { errorMessage } from "@/app/errors";
import { useTabs } from "@/app/tabs";
import { t } from "@/i18n";
import { api } from "@/ipc/api";
import type { GroupView, HostView } from "@/ipc/types";
import { connectHost } from "@/session/connect";
import { leftOutBy } from "./logic";

export function openTerminal(hostId: string) {
  const tabs = useTabs.getState();
  const open = tabs.tabs.filter((tab) => tab.hostId === hostId);
  const tab = open.find((x) => x.status === "connected") ?? open[open.length - 1];
  if (tab) tabs.activate(tab.id);
  else void connectHost(hostId);
}

export async function setShownOnDashboard(id: string, shown: boolean) {
  try {
    await api.dashboard_set_shown(id, shown);
    await useVaultData.getState().reload();
  } catch (e) {
    toast(errorMessage(t, e), "error");
  }
}

export function dashboardSwitch(host: HostView, groups: ReadonlyMap<string, GroupView>) {
  switch (leftOutBy(host, groups)) {
    case "host":
      return { key: "dashboard.include", icon: "eye", run: () => void setShownOnDashboard(host.id, true) } as const;
    case "group":
      return {
        key: "dashboard.includeGroup",
        icon: "eye",
        run: () => void setShownOnDashboard(host.group_id!, true),
      } as const;
    case null:
      return {
        key: "dashboard.leaveOut",
        icon: "eye-slash",
        run: () => void setShownOnDashboard(host.id, false),
      } as const;
  }
}

export function retryHost(hostId: string) {
  void api.dashboard_retry(hostId).catch((e) => toast(errorMessage(t, e), "error"));
}
