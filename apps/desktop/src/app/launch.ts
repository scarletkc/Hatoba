import { hostApi } from "@/features/hosts/hostApi";
import { launchAction } from "@/features/hosts/launchAction";
import { useHostsUi } from "@/features/hosts/ui";
import { api } from "@/ipc/api";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { connectTarget, connectTelnetTarget } from "@/session/connect";
import { listHosts, useVaultData } from "./data";
import { useApp } from "./store";
import { useTabs } from "./tabs";

function runLaunch(args: string[]) {
  const { hosts, telnetHosts, serialHosts } = useVaultData.getState();
  const action = launchAction(args, hosts, telnetHosts, serialHosts);
  switch (action?.kind) {
    case "host": {
      const host = listHosts().find((h) => h.id === action.hostId);
      if (host) void hostApi(host).connect();
      break;
    }
    case "target":
      void connectTarget(action.target);
      break;
    case "telnet":
      connectTelnetTarget(action.target.address, action.target.port);
      break;
    case "search":
      useApp.getState().navigate({ kind: "hosts", group: null });
      useHostsUi.getState().clearFilters();
      useTabs.getState().activate("home");
      useApp.getState().focusSearch(action.text);
      break;
  }
}

/** Launches while locked wait in the backend until unlock. */
export function useLaunches(unlocked: boolean) {
  // The backend hands launches over only while the vault is unlocked, so what this takes runs
  // even if the effect has ended since.
  const take = () => {
    api
      .launch_take()
      .then((launches) => launches.forEach(runLaunch))
      .catch(() => {});
  };
  // Taken once the listener is up, so a launch between the two is not left waiting.
  useBackendEvent("app://launch", take, { enabled: unlocked, onSubscribed: take });
}
