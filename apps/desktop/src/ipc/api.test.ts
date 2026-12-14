import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({
  tauriCreates: 0,
  mockCreates: 0,
}));

const backend = vi.hoisted(() => ({
  settings_save: vi.fn(),
  hosts_list: vi.fn(),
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
    return { app_info: async () => ({ backend: "mock" }), ...backend };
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

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const settle = () => new Promise((resolve) => setTimeout(resolve));

describe("serialQueue", () => {
  let serialQueue: typeof import("./api").serialQueue;

  beforeEach(async () => {
    ({ serialQueue } = await import("./api"));
  });

  it("starts a call only once the previous one has settled, even when the first is slower", async () => {
    const queue = serialQueue();
    const first = deferred<string>();
    const started: string[] = [];
    const a = queue(() => {
      started.push("a");
      return first.promise;
    });
    const b = queue(async () => {
      started.push("b");
      return "b";
    });
    await settle();
    expect(started).toEqual(["a"]);
    first.resolve("a");
    await expect(a).resolves.toBe("a");
    await expect(b).resolves.toBe("b");
    expect(started).toEqual(["a", "b"]);
  });

  it("gives each caller its own result or error, and goes on after a rejection", async () => {
    const queue = serialQueue();
    const error = new Error("refused");
    const a = queue(async () => 1);
    const b = queue(() => Promise.reject(error));
    const c = queue(async () => 3);
    await expect(a).resolves.toBe(1);
    await expect(b).rejects.toBe(error);
    await expect(c).resolves.toBe(3);
  });
});

describe("api call order", () => {
  beforeEach(() => {
    backend.settings_save.mockReset();
    backend.hosts_list.mockReset();
    setEnv(true, "development");
  });

  afterEach(() => {
    setEnv(origDev, origMode);
  });

  it("runs the calls of a last-write-wins command in call order", async () => {
    const { api } = await freshApi();
    const first = deferred<null>();
    backend.settings_save.mockImplementationOnce(() => first.promise).mockResolvedValueOnce(null);
    const a = api.settings_save({ terminal: { font_size: 13 } } as never);
    const b = api.settings_save({ terminal: { font_size: 14 } } as never);
    await vi.waitFor(() => expect(backend.settings_save).toHaveBeenCalledTimes(1));
    await settle();
    expect(backend.settings_save).toHaveBeenCalledTimes(1);
    first.resolve(null);
    await Promise.all([a, b]);
    expect(backend.settings_save.mock.calls).toEqual([
      [{ terminal: { font_size: 13 } }],
      [{ terminal: { font_size: 14 } }],
    ]);
  });

  it("leaves other commands concurrent", async () => {
    const { api } = await freshApi();
    const first = deferred<never[]>();
    backend.hosts_list.mockImplementationOnce(() => first.promise).mockResolvedValueOnce([]);
    const a = api.hosts_list();
    await expect(api.hosts_list()).resolves.toEqual([]);
    first.resolve([]);
    await a;
  });
});
