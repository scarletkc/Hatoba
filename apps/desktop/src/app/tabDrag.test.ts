import type { PointerEvent as ReactPointerEvent } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { TabDrag, dropIndex, shiftOf, type Slot } from "./tabDrag";
import { useTabs } from "./tabs";

// Three rows 100, 60 and 80 px tall, 2 px apart.
const slots: Slot[] = [
  { top: 0, height: 100 },
  { top: 102, height: 60 },
  { top: 164, height: 80 },
];

describe("dropIndex", () => {
  it("moves down once the bottom edge passes a neighbour's middle", () => {
    expect(dropIndex(slots, 0, 0)).toBe(0);
    expect(dropIndex(slots, 0, 31)).toBe(0);
    expect(dropIndex(slots, 0, 33)).toBe(1);
    expect(dropIndex(slots, 0, 144)).toBe(2);
  });

  it("moves up once the top edge passes a neighbour's middle", () => {
    expect(dropIndex(slots, 2, 164)).toBe(2);
    expect(dropIndex(slots, 2, 133)).toBe(2);
    expect(dropIndex(slots, 2, 131)).toBe(1);
    expect(dropIndex(slots, 2, 51)).toBe(1);
    expect(dropIndex(slots, 2, 49)).toBe(0);
  });
});

describe("shiftOf", () => {
  it("moves the rows passed over by the dragged row's step", () => {
    expect([0, 1, 2, 3].map((i) => shiftOf(i, 0, 2, 102))).toEqual([0, -102, -102, 0]);
    expect([0, 1, 2, 3].map((i) => shiftOf(i, 3, 1, 62))).toEqual([0, 62, 62, 0]);
    expect([0, 1, 2].map((i) => shiftOf(i, 1, 1, 62))).toEqual([0, 0, 0]);
  });
});

describe("moveTab", () => {
  const ids = () => useTabs.getState().tabs.map((t) => t.title);

  beforeEach(() => {
    useTabs.setState({ tabs: [], active: "home" });
    for (const title of ["a", "b", "c"]) useTabs.getState().openSession({ hostId: title, target: null }, title);
  });

  it("moves a tab to an index among the session tabs", () => {
    const [a, , c] = useTabs.getState().tabs;
    useTabs.getState().moveTab(a.id, 2);
    expect(ids()).toEqual(["b", "c", "a"]);
    useTabs.getState().moveTab(c.id, 0);
    expect(ids()).toEqual(["c", "b", "a"]);
  });

  it("leaves the tabs alone for their own place or an unknown tab", () => {
    const before = useTabs.getState().tabs;
    useTabs.getState().moveTab(before[1].id, 1);
    useTabs.getState().moveTab("gone", 0);
    expect(useTabs.getState().tabs).toBe(before);
  });
});

describe("TabDrag", () => {
  let list: HTMLElement;
  let drag: TabDrag;
  const el = (title: string) => list.querySelector<HTMLElement>(`[data-title="${title}"]`)!;
  const tabOf = (title: string) => useTabs.getState().tabs.find((t) => t.title === title)!;
  const press = (title: string, target: Element = el(title)) =>
    drag.down(
      {
        button: 0,
        target,
        currentTarget: el(title),
        pointerId: 1,
        clientY: 10,
      } as unknown as ReactPointerEvent<HTMLElement>,
      tabOf(title).id,
    );
  const pointer = (type: string, clientY: number) => {
    const e = new MouseEvent(type, { clientY });
    Object.defineProperty(e, "pointerId", { value: 1 });
    window.dispatchEvent(e);
  };
  const moveTo = (clientY: number) => pointer("pointermove", clientY);
  const order = () => useTabs.getState().tabs.map((t) => t.title);

  beforeEach(() => {
    useTabs.setState({ tabs: [], active: "home" });
    list = document.createElement("div");
    // jsdom lays nothing out: the rows are 100, 60 and 80 px tall, one under another.
    const places = { a: [0, 100], b: [100, 60], c: [160, 80] };
    for (const [title, [top, height]] of Object.entries(places)) {
      const id = useTabs.getState().openSession({ hostId: title, target: null }, title);
      list.insertAdjacentHTML(
        "beforeend",
        `<button data-tab-id="${id}" data-title="${title}"><span role="button">x</span></button>`,
      );
      el(title).getBoundingClientRect = () => ({ top, height }) as DOMRect;
    }
    document.body.append(list);
    useTabs.getState().activate("home");
    drag = new TabDrag();
  });

  afterEach(() => {
    drag.dispose();
    list.remove();
  });

  it("brings a pressed tab to the front, but not for its close button", () => {
    press("a", el("a").querySelector("span")!);
    expect(useTabs.getState().active).toBe("home");
    press("b");
    expect(useTabs.getState().active).toBe(tabOf("b").id);
  });

  it("ends a press when its tab closes before the drag starts", () => {
    press("b");
    useTabs.getState().closeTab(tabOf("b").id);
    el("b").remove();
    drag.rendered(useTabs.getState().tabs);
    expect(() => moveTo(40)).not.toThrow();
    expect(list.querySelector("[data-dragging]")).toBeNull();
    press("a");
    moveTo(40);
    expect(el("a").hasAttribute("data-dragging")).toBe(true);
  });

  it("does not drag a row that left the list", () => {
    press("b");
    const gone = el("b");
    gone.remove();
    expect(() => moveTo(40)).not.toThrow();
    expect(gone.hasAttribute("data-dragging")).toBe(false);
    press("a");
    moveTo(40);
    expect(el("a").hasAttribute("data-dragging")).toBe(true);
  });

  it("moves a tab where it is let go", () => {
    press("a");
    moveTo(110);
    expect(el("a").style.transform).toBe("translateY(100px)");
    expect(el("b").style.transform).toBe("translateY(-100px)");
    expect(el("c").style.transform).toBe("");
    pointer("pointerup", 110);
    expect(order()).toEqual(["b", "a", "c"]);
    expect(useTabs.getState().active).toBe(tabOf("a").id);
    drag.rendered(useTabs.getState().tabs);
    expect(el("b").style.transform).toBe("");
  });

  it("puts a tab back on Escape", () => {
    press("c");
    moveTo(-300);
    expect(el("c").style.transform).toBe("translateY(-160px)");
    expect([el("a").style.transform, el("b").style.transform]).toEqual(["translateY(80px)", "translateY(80px)"]);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect([el("a").style.transform, el("b").style.transform]).toEqual(["", ""]);
    pointer("pointerup", -300);
    expect(order()).toEqual(["a", "b", "c"]);
  });

  it("puts a row back when its list scrolls, but not for other scrolling", () => {
    const other = document.createElement("div");
    document.body.append(other);
    press("a");
    moveTo(110);
    other.dispatchEvent(new Event("scroll"));
    expect(el("a").style.transform).toBe("translateY(100px)");
    list.dispatchEvent(new Event("scroll"));
    expect([el("a").style.transform, el("b").style.transform]).toEqual(["", ""]);
    pointer("pointerup", 110);
    expect(order()).toEqual(["a", "b", "c"]);
    other.remove();
  });
});
