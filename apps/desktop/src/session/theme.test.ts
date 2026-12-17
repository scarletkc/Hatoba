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

const { useApp } = await import("@/app/store");
const { beginTermSave, endTermSave, noteTermEdit, useTermSettings, watchTerminalAppearance } = await import("./theme");

const emit = <T>(event: string, payload: T) => ipc.handlers.get(event)?.(payload as never);
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  ipc.terminal = { font_size: 15 };
  ipc.reads = 0;
  useApp.setState({ phase: "unlocked" });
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

  it("are read again when the vault's items change while unlocked, not while locked or on sync status", async () => {
    watchTerminalAppearance();
    await flush();
    ipc.reads = 0;
    emit("sync://status", { state: "syncing" });
    emit("sync://status", { state: "idle" });
    emit("vault://changed", { scope: "ai" });
    useApp.setState({ phase: "locked" });
    emit("vault://changed", { scope: "all" });
    await flush();
    expect(ipc.reads).toBe(0);
    useApp.setState({ phase: "unlocked" });
    await flush();
    ipc.reads = 0;
    emit("vault://changed", { scope: "all" });
    await flush();
    expect(ipc.reads).toBe(1);
  });

  it("defers reloads while a local font zoom save is in flight and reads once settled", async () => {
    watchTerminalAppearance();
    await flush();
    ipc.reads = 0;

    noteTermEdit();
    useTermSettings.setState((s) => ({ settings: { ...s.settings, font_size: 18 } }));
    beginTermSave();

    // Intermediate save finishes on the backend and emits vault://changed with stale size 16.
    ipc.terminal = { font_size: 16 };
    emit("vault://changed", { scope: "all" });
    await flush();
    expect(ipc.reads).toBe(0);
    expect(useTermSettings.getState().settings.font_size).toBe(18);

    // Final save lands with 18 and releases the save guard; deferred reload runs once.
    ipc.terminal = { font_size: 18 };
    endTermSave(false);
    await flush();
    expect(ipc.reads).toBe(1);
    expect(useTermSettings.getState().settings.font_size).toBe(18);
  });

  it("reloads terminal settings when phase transitions to unlocked so updates during unlock are not missed", async () => {
    watchTerminalAppearance();
    await flush();
    useApp.setState({ phase: "locked" });
    await flush();
    ipc.reads = 0;

    // A sync pull during unlock emits vault://changed before phase becomes unlocked.
    ipc.terminal = { font_size: 20 };
    emit("vault://changed", { scope: "all" });
    await flush();
    expect(ipc.reads).toBe(0);

    // Completing unlock reloads the synced terminal settings.
    useApp.setState({ phase: "unlocked" });
    await flush();
    expect(ipc.reads).toBe(1);
    expect(useTermSettings.getState().settings.font_size).toBe(20);
  });
});
