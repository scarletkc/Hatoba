import { describe, expect, it, vi } from "vitest";
import type { LocalPrefs, VaultStatus } from "@/ipc/types";

const system = vi.hoisted(() => ({ reducesMotion: false }));

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", (query: string) => ({
  get matches() {
    return query.includes("reduced-motion") && system.reducesMotion;
  },
  addEventListener() {},
  removeEventListener() {},
}));

const backend = vi.hoisted(() => ({ pending: [] as ((status: VaultStatus) => void)[] }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { vault_status: () => new Promise<VaultStatus>((resolve) => backend.pending.push(resolve)) },
}));

const { applyPrefs, DEFAULT_PREFS, useApp } = await import("./store");

const status = (state: VaultStatus["state"]) => ({ state }) as VaultStatus;

describe("refreshVault", () => {
  it("keeps the newest status when an older read finishes last", async () => {
    const older = useApp.getState().refreshVault();
    const newer = useApp.getState().refreshVault();
    const [first, second] = backend.pending.splice(0);
    second!(status("locked"));
    await newer;
    first!(status("unlocked"));
    expect((await older).state).toBe("unlocked");
    expect(useApp.getState().vault?.state).toBe("locked");
  });
});

describe("applyPrefs", () => {
  it("reduces motion when the setting says so, and with the system only while it follows it", () => {
    const motion = (reduce_motion: LocalPrefs["reduce_motion"], systemReduces: boolean) => {
      system.reducesMotion = systemReduces;
      applyPrefs({ ...DEFAULT_PREFS, reduce_motion });
      return document.documentElement.dataset.motion;
    };
    expect(motion("system", false)).toBeUndefined();
    expect(motion("system", true)).toBe("reduce");
    expect(motion("on", false)).toBe("reduce");
    expect(motion("off", true)).toBeUndefined();
  });
});
