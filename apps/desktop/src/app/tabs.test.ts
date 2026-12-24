import { expect, it, vi } from "vitest";

it("gives no tab the id of a tab from before a reload", async () => {
  vi.useFakeTimers();
  const ids = new Set<string>();
  for (let page = 0; page < 2; page++) {
    vi.advanceTimersByTime(1);
    vi.resetModules();
    const { useTabs } = await import("./tabs");
    for (let i = 0; i < 2; i++) ids.add(useTabs.getState().openSession({ hostId: "h1", target: null }, "web-01"));
  }
  vi.useRealTimers();
  expect(ids.size).toBe(4);
});
