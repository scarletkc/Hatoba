import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const {
  SIDEBAR_MIN_WIDTH,
  SIDEBAR_SNAP,
  closeSidebarOverlay,
  edgeDrag,
  holdPeek,
  keepPeek,
  leavePeek,
  peekFromToggle,
  sidebarFits,
  sidebarMode,
  sidebarShown,
  toggleSidebar,
  useSidebar,
  widestFitting,
} = await import("./sidebarLayout");
const { useApp } = await import("./store");

// A sidebar whose left edge is at x = 20 (Linux's margin around a floating window), grabbed 2 px right of its edge.
const left = 20;
const offset = 2;
const at = (pointer: number, widest = 320) => edgeDrag(pointer, left, offset, widest);

describe("edgeDrag", () => {
  it("follows the pointer, keeping where the edge was grabbed", () => {
    expect(at(left + 250 + offset)).toEqual({ width: 250, cursor: "col-resize" });
    expect(at(left + 220.4 + offset)).toEqual({ width: 220, cursor: "col-resize" });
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

describe("peeking from the toggle", () => {
  const mode = () => sidebarMode(useApp.getState().prefs.sidebar_collapsed, useSidebar.getState());
  const shown = () => sidebarShown(useApp.getState().prefs.sidebar_collapsed, useSidebar.getState());
  const collapse = (sidebar_collapsed: boolean) =>
    useApp.setState({ prefs: { ...useApp.getState().prefs, sidebar_collapsed } });

  beforeEach(() => {
    vi.useFakeTimers();
    useSidebar.setState({ dragWidth: null, narrow: false, overlay: false, peek: false });
    collapse(true);
  });
  afterEach(() => {
    closeSidebarOverlay();
    vi.useRealTimers();
  });

  it("shows a hidden sidebar over the content after a moment on the toggle, and not when passing over it", () => {
    peekFromToggle();
    leavePeek();
    vi.advanceTimersByTime(1000);
    expect(mode()).toBe("hidden");

    peekFromToggle();
    vi.advanceTimersByTime(149);
    expect(mode()).toBe("hidden");
    vi.advanceTimersByTime(1);
    expect(mode()).toBe("overlay");
  });

  it("stays while the pointer crosses from the toggle onto the sidebar, and goes once it leaves both", () => {
    peekFromToggle();
    vi.advanceTimersByTime(150);
    leavePeek();
    vi.advanceTimersByTime(200);
    holdPeek();
    vi.advanceTimersByTime(1000);
    expect(mode()).toBe("overlay");
    leavePeek();
    vi.advanceTimersByTime(300);
    expect(mode()).toBe("hidden");
  });

  it("is kept by a press in it until the overlay closes", () => {
    peekFromToggle();
    vi.advanceTimersByTime(150);
    keepPeek();
    leavePeek();
    vi.advanceTimersByTime(1000);
    expect(mode()).toBe("overlay");
    closeSidebarOverlay();
    expect(mode()).toBe("hidden");
  });

  it("does nothing while the sidebar is in its place", () => {
    collapse(false);
    peekFromToggle();
    vi.advanceTimersByTime(1000);
    expect(useSidebar.getState().peek).toBe(false);
    expect(mode()).toBe("inline");
  });

  it("puts the sidebar back in its place on a click, or keeps it over a narrow window", () => {
    peekFromToggle();
    vi.advanceTimersByTime(150);
    toggleSidebar();
    expect(mode()).toBe("inline");

    useSidebar.setState({ narrow: true });
    peekFromToggle();
    vi.advanceTimersByTime(150);
    toggleSidebar();
    leavePeek();
    vi.advanceTimersByTime(1000);
    expect(useSidebar.getState()).toMatchObject({ overlay: true, peek: false });
  });

  it("counts a peek over a wide window as hidden, even once a press keeps it, since the toggle shows it then", () => {
    peekFromToggle();
    vi.advanceTimersByTime(150);
    expect(shown()).toBe(false);
    keepPeek();
    expect(shown()).toBe(false);
    toggleSidebar();
    expect(shown()).toBe(true);
  });

  it("counts a kept peek over a narrow window as shown, since the toggle hides it then", () => {
    useSidebar.setState({ narrow: true });
    peekFromToggle();
    vi.advanceTimersByTime(150);
    expect(shown()).toBe(false);
    keepPeek();
    expect(shown()).toBe(true);
    toggleSidebar();
    expect(shown()).toBe(false);
  });
});
