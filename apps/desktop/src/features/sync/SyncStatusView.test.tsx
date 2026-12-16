import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { syncStatus } from "@/ipc/mock/data";
import type { SyncStatus, WorkerUpdate } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    sync_check_worker: async () => {},
    sync_devices: async () => [],
  },
}));

const opened: string[] = [];
vi.mock("@/lib/external", async (importActual) => ({
  ...(await importActual<typeof import("@/lib/external")>()),
  openExternal: async (url: string) => void opened.push(url),
}));

const { SyncStatusView } = await import("./SyncStatusView");
const { SELF_HOST_UPDATE_URL } = await import("@/lib/external");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLElement | null = null;
beforeEach(() => {
  opened.length = 0;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

const show = (worker: SyncStatus["worker"], self_hosted = false) =>
  act(async () =>
    root!.render(<SyncStatusView status={{ ...syncStatus(), worker, self_hosted }} onReview={() => {}} />),
  );
const updateButtons = () =>
  [...host!.querySelectorAll("button")].filter((b) => /更新 Worker|Update Worker/.test(b.textContent ?? ""));
const notice = () => host!.querySelector("[role=status]");
const guideLinks = () =>
  [...host!.querySelectorAll("button")].filter((b) => /升级步骤|Upgrade steps/.test(b.textContent ?? ""));

describe("Worker version", () => {
  const available = { kind: "available", bundled: "0.2.0", dismissed: false } as const;

  it("shows the version of a Worker that needs no update", async () => {
    await show({ version: "0.2.0", update: null });
    expect(host!.textContent).toContain("0.2.0");
    expect(updateButtons()).toHaveLength(0);
  });

  it("keeps Update Worker within reach after the notice is dismissed", async () => {
    await show({ version: "0.1.0", update: available });
    expect(notice()).not.toBeNull();
    expect(updateButtons()).toHaveLength(1);

    await show({ version: "0.1.0", update: { ...available, dismissed: true } });
    expect(notice()).toBeNull();
    expect(updateButtons()).toHaveLength(1);
  });
});

describe("Self-hosted server", () => {
  const server = (update: WorkerUpdate | null) => ({ version: "0.1.0", update });

  it.each(["available", "required"] as const)(
    "points an update (%s) to the guide, never to Update Worker",
    async (kind) => {
      await show(server({ kind, bundled: "0.2.0", dismissed: false }), true);
      expect(notice()).not.toBeNull();
      expect(updateButtons()).toHaveLength(0);
      expect(guideLinks()).toHaveLength(1);

      act(() => guideLinks()[0].click());
      expect(opened).toEqual([SELF_HOST_UPDATE_URL]);
      expect(document.querySelector("[role=dialog]")).toBeNull();
    },
  );

  it("keeps the guide within reach after the notice is dismissed", async () => {
    await show(server({ kind: "available", bundled: "0.2.0", dismissed: true }), true);
    expect(notice()).toBeNull();
    expect(updateButtons()).toHaveLength(0);
    expect(guideLinks()).toHaveLength(1);
  });

  it("names the server, not a Worker", async () => {
    await show(server(null), true);
    expect(host!.textContent).toMatch(/自托管服务器|Self-Hosted Server/);
    expect(host!.textContent).not.toMatch(/Worker/);
  });
});
