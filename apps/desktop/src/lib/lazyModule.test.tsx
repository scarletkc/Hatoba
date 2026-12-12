import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { lazyModule, useLazyModule, type LazyModule } from "./lazyModule";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** An importer that fails `failures` times, then gives `{ name }`. */
function importer(failures = 0) {
  const calls = { count: 0 };
  const load = vi.fn(async () => {
    calls.count++;
    if (calls.count <= failures) throw new Error("chunk failed");
    return { name: "part" };
  });
  return { load, calls };
}

describe("lazyModule", () => {
  it("imports once for calls that overlap, and keeps the module", async () => {
    const { load } = importer();
    const part = lazyModule(load);
    expect(part.current()).toBeNull();
    const [a, b] = await Promise.all([part.load(), part.load()]);
    expect(a).toBe(b);
    expect(part.current()).toBe(a);
    await part.load();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("imports again after a failed preload", async () => {
    const { load } = importer(1);
    const part = lazyModule(load);
    part.preload();
    await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(1));
    await Promise.resolve();
    expect(part.current()).toBeNull();
    await expect(part.load()).resolves.toEqual({ name: "part" });
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("tells subscribers once the module is there", async () => {
    const part = lazyModule(importer().load);
    const listener = vi.fn();
    part.subscribe(listener);
    await part.load();
    expect(listener).toHaveBeenCalledTimes(1);
  });
});

describe("useLazyModule", () => {
  let unmount: (() => void) | null = null;
  afterEach(() => {
    act(() => unmount?.());
    unmount = null;
    vi.restoreAllMocks();
  });

  function Probe({ part, needed }: { part: LazyModule<{ name: string }>; needed: boolean }) {
    const { module, failed, retry } = useLazyModule(part, needed);
    if (failed)
      return (
        <button type="button" onClick={retry}>
          retry
        </button>
      );
    return <span>{module?.name ?? "waiting"}</span>;
  }

  function mount(part: LazyModule<{ name: string }>, needed: boolean) {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    const render = (next: boolean) => act(async () => root.render(<Probe part={part} needed={next} />));
    unmount = () => {
      root.unmount();
      host.remove();
    };
    return { host, render, ready: render(needed) };
  }

  it("loads only while needed", async () => {
    const { load } = importer();
    const part = lazyModule(load);
    const view = mount(part, false);
    await view.ready;
    expect(load).not.toHaveBeenCalled();
    await view.render(true);
    await vi.waitFor(() => expect(view.host.textContent).toBe("part"));
  });

  it("shows a failure until the retry, which loads again", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { load } = importer(1);
    const view = mount(lazyModule(load), true);
    await view.ready;
    await vi.waitFor(() => expect(view.host.textContent).toBe("retry"));
    expect(load).toHaveBeenCalledTimes(1);
    await act(async () => view.host.querySelector("button")!.click());
    await vi.waitFor(() => expect(view.host.textContent).toBe("part"));
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("drops the failure when another load brings the module", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { load } = importer(1);
    const part = lazyModule(load);
    const view = mount(part, true);
    await view.ready;
    await vi.waitFor(() => expect(view.host.textContent).toBe("retry"));
    await act(async () => void (await part.load()));
    expect(view.host.textContent).toBe("part");
  });

  it("tries again on its own when needed again after a failure", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { load } = importer(1);
    const view = mount(lazyModule(load), true);
    await view.ready;
    await vi.waitFor(() => expect(view.host.textContent).toBe("retry"));
    await view.render(false);
    expect(view.host.textContent).toBe("waiting");
    await view.render(true);
    await vi.waitFor(() => expect(view.host.textContent).toBe("part"));
  });
});
