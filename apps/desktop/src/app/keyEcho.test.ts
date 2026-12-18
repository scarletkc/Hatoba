import { describe, expect, it } from "vitest";
import { isEcho } from "./keyEcho";

describe("isEcho", () => {
  it("skips the second delivery of one press, whichever path brings it first", () => {
    expect(isEcho("sidebar", "key", 1000)).toBe(false);
    expect(isEcho("sidebar", "menu", 1010)).toBe(true);
    expect(isEcho("lock", "menu", 2000)).toBe(false);
    expect(isEcho("lock", "key", 2005)).toBe(true);
  });

  it("runs repeated presses, other actions and a late item", () => {
    expect(isEcho("zoom:in", "key", 3000)).toBe(false);
    expect(isEcho("zoom:in", "key", 3050)).toBe(false);
    expect(isEcho("zoom:out", "menu", 3100)).toBe(false);
    expect(isEcho("sidebar", "key", 4000)).toBe(false);
    expect(isEcho("sidebar", "menu", 4600)).toBe(false);
    // Each echo is skipped once: a third delivery is a press of its own.
    expect(isEcho("aiPanel", "key", 5000)).toBe(false);
    expect(isEcho("aiPanel", "menu", 5010)).toBe(true);
    expect(isEcho("aiPanel", "key", 5020)).toBe(false);
  });
});
