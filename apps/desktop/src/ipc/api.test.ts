import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({
  tauriCreates: 0,
  mockCreates: 0,
}));

vi.mock("./tauri", () => ({
  createTauriApi: () => {
    seen.tauriCreates++;
    return { app_info: async () => ({ backend: "tauri" }) };
  },
}));

vi.mock("./mock", () => ({
  createMockApi: () => {
    seen.mockCreates++;
    return { app_info: async () => ({ backend: "mock" }) };
  },
}));

const origDev = import.meta.env.DEV;
const origMode = import.meta.env.MODE;

function setEnv(dev: boolean, mode: string) {
  (import.meta.env as Record<string, unknown>).DEV = dev;
  (import.meta.env as Record<string, unknown>).MODE = mode;
}

async function freshApi() {
  vi.resetModules();
  const { api } = await import("./api");
  // Wrap in a plain object so `await` does not treat the `api` Proxy as a thenable via `.then`.
  return { api };
}

describe("api backend selection", () => {
  beforeEach(() => {
    seen.tauriCreates = 0;
    seen.mockCreates = 0;
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    setEnv(origDev, origMode);
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    setEnv(origDev, origMode);
  });

  it("uses the Tauri backend when running inside Tauri, even in production mode", async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    setEnv(false, "production");
    const { api } = await freshApi();

    const [a, b] = await Promise.all([api.app_info(), api.app_info()]);
    expect(a).toEqual({ backend: "tauri" });
    expect(b).toEqual({ backend: "tauri" });
    expect(seen).toEqual({ tauriCreates: 1, mockCreates: 0 });
  });

  it("uses the mock backend outside Tauri in dev mode", async () => {
    setEnv(true, "development");
    const { api } = await freshApi();

    await expect(api.app_info()).resolves.toEqual({ backend: "mock" });
    expect(seen).toEqual({ tauriCreates: 0, mockCreates: 1 });
  });

  it("uses the mock backend outside Tauri in demo mode", async () => {
    setEnv(false, "demo");
    const { api } = await freshApi();

    await expect(api.app_info()).resolves.toEqual({ backend: "mock" });
    expect(seen).toEqual({ tauriCreates: 0, mockCreates: 1 });
  });

  it("rejects with a clear error when a production non-demo build runs outside Tauri", async () => {
    setEnv(false, "production");
    const { api } = await freshApi();

    await expect(api.app_info()).rejects.toMatchObject({
      code: "internal",
      detail: expect.stringMatching(/Tauri/i),
    });
    expect(seen).toEqual({ tauriCreates: 0, mockCreates: 0 });
  });
});
