import { describe, expect, it, vi } from "vitest";
import type { VaultStatus } from "@/ipc/types";

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const backend = vi.hoisted(() => ({ pending: [] as ((status: VaultStatus) => void)[] }));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { vault_status: () => new Promise<VaultStatus>((resolve) => backend.pending.push(resolve)) },
}));

const { useApp } = await import("./store");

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
