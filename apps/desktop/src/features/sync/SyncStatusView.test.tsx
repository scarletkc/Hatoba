import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { syncStatus } from "@/ipc/mock/data";
import type { SyncStatus } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    sync_check_worker: async () => {},
    sync_devices: async () => [],
  },
}));

const { SyncStatusView } = await import("./SyncStatusView");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLElement | null = null;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

const show = (worker: SyncStatus["worker"]) =>
  act(async () => root!.render(<SyncStatusView status={{ ...syncStatus(), worker }} onReview={() => {}} />));
const updateButtons = () =>
  [...host!.querySelectorAll("button")].filter((b) => /更新 Worker|Update Worker/.test(b.textContent ?? ""));
const notice = () => host!.querySelector("[role=status]");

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
