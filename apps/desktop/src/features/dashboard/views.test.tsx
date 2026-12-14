import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HostView } from "@/ipc/types";
import type { HostReadout } from "./readings";
import type { View } from "./views";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { t } = await import("@/i18n");
const { HostDetail } = await import("./HostDetail");
const { HostCard, StatsRow } = await import("./views");

const enT: View["t"] = Object.assign((...args: Parameters<typeof t>) => t(...args), { locale: "en" as const });

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

const hostView: HostView = {
  id: "h1",
  name: "prod-1",
  address: "10.0.0.1",
  port: 22,
  username: "ops",
  auth_kind: "password",
  has_password: false,
  key_id: null,
  group_id: null,
  tags: [],
  favorite: false,
  sort: 0,
  jump_host_id: null,
  proxy_mode: "device_default",
  proxy_id: null,
  note: "",
  ai_notes: "",
  updated_at: 0,
  last_connected_at: null,
  os: "linux",
  show_stats: true,
  dashboard: true,
  env: [],
};

const view: View = {
  t: enT,
  alerts: { cpu: 85, mem: 85, disk: 90 },
  groups: new Map(),
  stats: true,
  tagRow: false,
  connectLabel: "Connect",
  onSelect: vi.fn(),
  onConnect: vi.fn(),
  onContext: vi.fn(),
};

const readout: HostReadout = {
  phase: "reading",
  online: true,
  os: "linux",
  tab: false,
  hold: null,
  error: null,
  system: null,
  history: [
    {
      at: Date.now(),
      cpu_percent: 35,
      cpus: 4,
      load: [0.5, 0.4, 0.3],
      mem_total: 100,
      mem_used: 120,
      swap_total: 0,
      swap_used: 0,
      net_rx_rate: 0,
      net_tx_rate: 0,
      net_interfaces: [],
      disk_total: 100,
      disk_used: 0,
      disk_available: 100,
      uptime_secs: 60,
      net_rx_total: 0,
      net_tx_total: 0,
      mounts: [{ source: "/dev/vda1", mount_point: "/", total: 100, used: 0, available: 100 }],
    },
  ],
};

function render(node: ReactNode) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  act(() => root.render(node));
  unmount = () => {
    root.unmount();
    el.remove();
  };
  return el;
}

describe("dashboard meters", () => {
  it("positions card and table meter fills with clamped translateX instead of width", () => {
    const card = render(
      <HostCard
        host={hostView}
        selected={false}
        readout={readout}
        leftOut={null}
        readAt={null}
        dot="var(--green)"
        last=""
        failed={false}
        view={view}
      />,
    );
    const cardFills = [...card.querySelectorAll<HTMLElement>('[role="meter"] > span')];
    expect(cardFills.map((f) => f.style.transform)).toEqual([
      "translateX(-65%)",
      "translateX(0%)",
      "translateX(-100%)",
    ]);
    for (const f of cardFills) expect(f.style.width).toBe("");
    act(() => unmount?.());
    unmount = null;

    const row = render(
      <StatsRow
        host={hostView}
        selected={false}
        readout={readout}
        leftOut={null}
        readAt={null}
        columns={["cpu", "memory", "disk"]}
        view={view}
      />,
    );
    const miniFills = [...row.querySelectorAll<HTMLElement>("span")].filter((el) =>
      el.style.transform.startsWith("translateX("),
    );
    expect(miniFills.map((f) => f.style.transform)).toEqual([
      "translateX(-65%)",
      "translateX(0%)",
      "translateX(-100%)",
    ]);
    for (const f of miniFills) expect(f.style.width).toBe("");
    act(() => unmount?.());
    unmount = null;

    render(
      <HostDetail
        host={hostView}
        readout={readout}
        shown
        groups={new Map()}
        interval={3}
        alerts={view.alerts}
        onClose={vi.fn()}
      />,
    );
    const detailFills = [...document.body.querySelectorAll<HTMLElement>('[role="meter"] > div')];
    expect(detailFills.map((f) => f.style.transform)).toEqual(["translateX(0%)", "translateX(-100%)"]);
    for (const f of detailFills) expect(f.style.width).toBe("");
  });
});
