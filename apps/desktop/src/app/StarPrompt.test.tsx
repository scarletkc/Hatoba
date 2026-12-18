import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AvailableUpdate, HostView, TelnetHostView } from "@/ipc/types";

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    star_prompt_get: async () => ({ first_seen_at: Date.now() - 2 * 24 * 60 * 60 * 1000, done: false }),
    star_prompt_done: async () => {},
  },
}));

import { StarPrompt } from "./StarPrompt";
import { useVaultData } from "./data";
import { useTabs } from "./tabs";
import { useOfferedUpdate, useUpdate } from "./update";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const host = (last_connected_at: number | null) => ({ id: "h1", last_connected_at }) as HostView;
const telnetHost = (last_connected_at: number | null) => ({ id: "t1", last_connected_at }) as TelnetHostView;

let offered = false;
function Probe() {
  offered = useOfferedUpdate() !== null;
  return null;
}

let unmount: (() => void) | null = null;
async function shown(): Promise<boolean> {
  const container = document.createElement("div");
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () =>
    root.render(
      <>
        <StarPrompt />
        <Probe />
      </>,
    ),
  );
  return container.querySelector("section") !== null;
}

beforeEach(() => {
  useTabs.setState({ tabs: [], active: "home", connectedOnce: false });
  useVaultData.setState({ hosts: [host(null)], telnetHosts: [telnetHost(null)] });
  useUpdate.setState({ result: null });
});

afterEach(() => {
  unmount?.();
  unmount = null;
});

describe("StarPrompt", () => {
  it("stays hidden until this device has connected", async () => {
    expect(await shown()).toBe(false);
  });

  it("shows in this launch after a connection that no host records", async () => {
    useTabs.setState({ connectedOnce: true });
    expect(await shown()).toBe(true);
  });

  it("shows on launch when an SSH or Telnet host was connected to before", async () => {
    useVaultData.setState({ hosts: [host(1)] });
    expect(await shown()).toBe(true);
    unmount?.();
    useVaultData.setState({ hosts: [host(null)], telnetHosts: [telnetHost(1)] });
    expect(await shown()).toBe(true);
  });

  it("shows while an update is offered", async () => {
    useVaultData.setState({ hosts: [host(1)] });
    useUpdate.setState({ result: { current_version: "1.0.0", update: { version: "1.1.0" } as AvailableUpdate } });
    expect(await shown()).toBe(true);
    expect(offered).toBe(true);
  });

  it("stays off the session tabs", async () => {
    useVaultData.setState({ hosts: [host(1)] });
    useTabs.setState({ active: "tab-1" });
    expect(await shown()).toBe(false);
  });
});
