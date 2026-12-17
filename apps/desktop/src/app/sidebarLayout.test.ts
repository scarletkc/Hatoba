import { describe, expect, it, vi } from "vitest";

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { SIDEBAR_MIN_WIDTH, SIDEBAR_SNAP, edgeDrag, sidebarFits, widestFitting } = await import("./sidebarLayout");

// A sidebar whose left edge is at x = 20 (Linux's margin around a floating window), grabbed 2 px right of its edge.
const left = 20;
const offset = 2;
const at = (pointer: number, widest = 320) => edgeDrag(pointer, left, offset, widest);

describe("edgeDrag", () => {
  it("follows the pointer, keeping where the edge was grabbed", () => {
    expect(at(left + 250 + offset)).toEqual({ width: 250, cursor: "col-resize" });
    expect(at(left + 200.4 + offset)).toEqual({ width: 200, cursor: "col-resize" });
  });

  it("holds at the narrowest width with a one-way cursor until the snap point", () => {
    expect(at(left + SIDEBAR_MIN_WIDTH + offset)).toEqual({ width: SIDEBAR_MIN_WIDTH, cursor: "e-resize" });
    expect(at(left + 120)).toEqual({ width: SIDEBAR_MIN_WIDTH, cursor: "e-resize" });
    expect(at(left + SIDEBAR_SNAP)).toEqual({ width: SIDEBAR_MIN_WIDTH, cursor: "e-resize" });
  });

  it("folds away once the pointer is nearer the left edge than the snap point, and comes back past it", () => {
    expect(at(left + SIDEBAR_SNAP - 1)).toEqual({ width: 0, cursor: "e-resize" });
    expect(at(0)).toEqual({ width: 0, cursor: "e-resize" });
    expect(at(left + SIDEBAR_SNAP + 1).width).toBe(SIDEBAR_MIN_WIDTH);
  });

  it("stops at the widest width that fits, with the cursor pointing back", () => {
    expect(at(left + 600, 240)).toEqual({ width: 240, cursor: "w-resize" });
    expect(at(left + 240 + offset, 240)).toEqual({ width: 240, cursor: "w-resize" });
    expect(at(left + 239 + offset, 240)).toEqual({ width: 239, cursor: "col-resize" });
  });
});

describe("sidebarFits", () => {
  it("folds the sidebar away where the AI panel at its narrowest would leave the page too little", () => {
    expect(sidebarFits(980, 200, true, false)).toBe(true);
    expect(sidebarFits(979, 200, true, false)).toBe(false);
    expect(sidebarFits(860, 200, false, false)).toBe(true);
  });

  it("brings it back a little past where it folded, whatever width the AI panel prefers", () => {
    expect(sidebarFits(1011, 200, true, true)).toBe(false);
    expect(sidebarFits(1012, 200, true, true)).toBe(true);
  });

  it("lets the edge go only as far as the sidebar still fits", () => {
    expect(widestFitting(1100, true)).toBe(320);
    expect(widestFitting(1000, true)).toBe(220);
    expect(widestFitting(860, true)).toBe(SIDEBAR_MIN_WIDTH);
  });
});
