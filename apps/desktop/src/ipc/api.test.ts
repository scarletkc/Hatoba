import { describe, expect, it, vi } from "vitest";

const backend = vi.hoisted(() => ({
  settings_save: vi.fn(),
  hosts_list: vi.fn(),
}));

vi.mock("./mock", () => ({ createMockApi: () => backend }));

const { api, serialQueue } = await import("./api");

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

describe("api", () => {
  it("runs the calls of a last-write-wins command in call order", async () => {
    const first = deferred<null>();
    backend.settings_save.mockImplementationOnce(() => first.promise).mockResolvedValueOnce(null);
    const a = api.settings_save({ terminal: { font_size: 13 } } as never);
    const b = api.settings_save({ terminal: { font_size: 14 } } as never);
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
    const first = deferred<never[]>();
    backend.hosts_list.mockImplementationOnce(() => first.promise).mockResolvedValueOnce([]);
    const a = api.hosts_list();
    await expect(api.hosts_list()).resolves.toEqual([]);
    first.resolve([]);
    await a;
  });
});
