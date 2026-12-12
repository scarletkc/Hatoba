import { beforeEach, describe, expect, it, vi } from "vitest";
import type { TerminalSettings } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const ipc = vi.hoisted(() => ({
  handlers: new Map<string, (payload: never) => void>(),
  terminal: {} as Partial<TerminalSettings>,
  reads: 0,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async (event: string, handler: (payload: never) => void) => {
      ipc.handlers.set(event, handler);
      return () => {};
    },
    settings_get: async () => {
      ipc.reads++;
      return { terminal: { ...ipc.terminal } };
    },
  },
}));

const { useTermSettings, watchTerminalAppearance } = await import("./theme");

const emit = <T>(event: string, payload: T) => ipc.handlers.get(event)?.(payload as never);
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  ipc.terminal = { font_size: 15 };
  ipc.reads = 0;
});

describe("the terminal settings", () => {
  it("keeps the settings object when a read finds them unchanged", async () => {
    await useTermSettings.getState().reload();
    const before = useTermSettings.getState().settings;
    expect(before.font_size).toBe(15);
    await useTermSettings.getState().reload();
    expect(useTermSettings.getState().settings).toBe(before);
    ipc.terminal = { font_size: 16 };
    await useTermSettings.getState().reload();
    expect(useTermSettings.getState().settings.font_size).toBe(16);
  });

  it("are read again when the vault's items change, not when a sync status comes", async () => {
    watchTerminalAppearance();
    await flush();
    ipc.reads = 0;
    emit("sync://status", { state: "syncing" });
    emit("sync://status", { state: "idle" });
    emit("vault://changed", { scope: "ai" });
    await flush();
    expect(ipc.reads).toBe(0);
    emit("vault://changed", { scope: "all" });
    await flush();
    expect(ipc.reads).toBe(1);
  });
});
