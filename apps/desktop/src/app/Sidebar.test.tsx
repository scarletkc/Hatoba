import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "@/i18n";

// The store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const closed = vi.hoisted(() => [] as string[]);

vi.mock("@/session/connect", async (importActual) => ({
  ...(await importActual<typeof import("@/session/connect")>()),
  closeSessionTab: async (id: string) => void closed.push(id),
}));
vi.mock("@/session/session", async (importActual) => ({
  ...(await importActual<typeof import("@/session/session")>()),
  getSession: () => undefined,
}));

const { Sidebar, focusOutOfSidebar } = await import("./Sidebar");
const { sameTitleNumbers } = await import("./SessionList");
const { SIDEBAR_MIN_WIDTH, useSidebar } = await import("./sidebarLayout");
const { useApp } = await import("./store");
const { useTabs } = await import("./tabs");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let frame: HTMLDivElement;

function render() {
  root = createRoot(frame);
  act(() => root!.render(<Sidebar onNewTab={() => {}} />));
}

const nav = () => frame.querySelector("nav")!;
const pageRow = (label: string) =>
  Array.from(frame.querySelectorAll<HTMLButtonElement>("nav button")).find((b) => b.textContent === label)!;
const rows = () => Array.from(frame.querySelectorAll<HTMLElement>('[role="tab"]'));
const open = (title: string) => act(() => void useTabs.getState().openSession({ hostId: title, target: null }, title));

function fire(target: EventTarget, type: string, init: MouseEventInit & { pointerId?: number } = {}) {
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, ...init });
  Object.defineProperty(e, "pointerId", { value: init.pointerId ?? 1 });
  act(() => void target.dispatchEvent(e));
}

beforeEach(() => {
  useTabs.setState({ tabs: [], active: "home" });
  useApp.setState((s) => ({
    page: { kind: "hosts", group: null },
    prefs: { ...s.prefs, sidebar_width: 200, sidebar_collapsed: false, ai_panel_open: false },
  }));
  useSidebar.setState({ dragWidth: null, narrow: false, overlay: false });
  closed.length = 0;
  frame = document.createElement("div");
  document.body.append(frame);
});

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  frame.remove();
});

describe("focusOutOfSidebar", () => {
  it("moves the focus to the toggle only from inside the sidebar, not from the window around it", () => {
    document.body.innerHTML = `<div data-sidebar="inline">
      <header data-sidebar="inline"><button data-sidebar-toggle>Toggle</button></header>
      <nav data-sidebar-panel><button id="row">Row</button></nav>
      <input id="field" />
    </div>`;
    const field = document.getElementById("field")!;
    field.focus();
    focusOutOfSidebar();
    expect(document.activeElement).toBe(field);
    document.getElementById("row")!.focus();
    focusOutOfSidebar();
    expect(document.activeElement).toBe(document.querySelector("[data-sidebar-toggle]"));
    document.body.innerHTML = "";
  });
});

describe("sameTitleNumbers", () => {
  it("numbers the sessions that share a title from the second on, in the order they opened", () => {
    const tabs = [
      { id: "c", title: "web" },
      { id: "a", title: "web" },
      { id: "b", title: "db" },
      { id: "d", title: "web" },
    ];
    const opened = new Map([
      ["a", 0],
      ["b", 1],
      ["c", 2],
      ["d", 3],
    ]);
    expect(sameTitleNumbers(tabs, opened)).toEqual(
      new Map([
        ["c", 2],
        ["d", 3],
      ]),
    );
  });
});

describe("Sidebar pages", () => {
  it("selects the current page only while the pages are in front", () => {
    render();
    expect(pageRow(t("hosts.title")).getAttribute("aria-current")).toBe("page");
    open("web");
    expect(pageRow(t("hosts.title")).hasAttribute("aria-current")).toBe(false);
  });

  it("goes back to the page as it was left from a session, and to another page from the top", () => {
    const edit = { kind: "host-edit", hostId: "h1", groupId: null, back: null } as const;
    useApp.setState({ page: edit });
    render();
    open("web");
    act(() => pageRow(t("hosts.title")).click());
    expect(useApp.getState().page).toBe(edit);
    expect(useTabs.getState().active).toBe("home");
    act(() => pageRow(t("hosts.title")).click());
    expect(useApp.getState().page).toEqual({ kind: "hosts", group: null });
    act(() => pageRow(t("sidebar.keys")).click());
    expect(useApp.getState().page).toEqual({ kind: "keys" });
  });
});

describe("Sidebar sessions", () => {
  it("offers a new session while there is none", () => {
    render();
    expect(frame.querySelector('[role="tablist"]')).toBeNull();
    expect(pageRow(t("sidebar.newSession"))).toBeDefined();
    open("web");
    expect(rows().map((row) => row.textContent)).toEqual(["web"]);
  });

  it("numbers sessions that share a title, and keeps the numbers as they move", () => {
    render();
    open("web");
    open("db");
    open("web");
    expect(rows().map((row) => row.textContent)).toEqual(["web", "db", "web2"]);
    const [first, , second] = useTabs.getState().tabs;
    act(() => useTabs.getState().moveTab(second.id, 0));
    expect(rows().map((row) => row.textContent)).toEqual(["web2", "web", "db"]);
    act(() => useTabs.getState().closeTab(first.id));
    expect(rows().map((row) => row.textContent)).toEqual(["web", "db"]);
  });

  it("moves between sessions with the arrow keys, and is reached from the first while a page is in front", () => {
    render();
    open("a");
    open("b");
    open("c");
    act(() => useTabs.getState().activate("home"));
    expect(rows().map((row) => row.tabIndex)).toEqual([0, -1, -1]);
    const ids = useTabs.getState().tabs.map((tab) => tab.id);
    act(() => void rows()[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })));
    expect(useTabs.getState().active).toBe(ids[1]);
    act(() => void rows()[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true })));
    expect(useTabs.getState().active).toBe(ids[2]);
    expect(rows().map((row) => row.getAttribute("aria-selected"))).toEqual(["false", "false", "true"]);
  });

  it("closes a session with its × or a middle click", () => {
    render();
    open("a");
    open("b");
    const [a, b] = useTabs.getState().tabs;
    fire(rows()[0], "auxclick", { button: 1 });
    act(() => rows()[1].querySelector<HTMLElement>('[role="button"]')!.click());
    expect(closed).toEqual([a.id, b.id]);
    expect(useTabs.getState().active).toBe(b.id);
  });
});

describe("Sidebar over the content", () => {
  beforeEach(() => useSidebar.setState({ narrow: true, overlay: true }));

  it("has no resize handle", () => {
    render();
    expect(frame.querySelector('[role="separator"]')).toBeNull();
  });

  it("closes on a press outside it, but not on its toggle or its menu", () => {
    render();
    const toggle = document.createElement("button");
    toggle.dataset.sidebarToggle = "";
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    document.body.append(toggle, menu);
    fire(nav(), "pointerdown");
    fire(toggle, "pointerdown");
    fire(menu, "pointerdown");
    expect(useSidebar.getState().overlay).toBe(true);
    fire(document.body, "pointerdown");
    expect(useSidebar.getState().overlay).toBe(false);
    toggle.remove();
    menu.remove();
  });

  it("closes on Escape", () => {
    render();
    const key = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    act(() => void document.body.dispatchEvent(key));
    expect(useSidebar.getState().overlay).toBe(false);
    expect(key.defaultPrevented).toBe(true);
  });

  it("closes once a page or a session is chosen", () => {
    render();
    act(() => pageRow(t("sidebar.keys")).click());
    expect(useSidebar.getState().overlay).toBe(false);
    open("web");
    act(() => useSidebar.setState({ overlay: true }));
    act(() => rows()[0].click());
    expect(useSidebar.getState().overlay).toBe(false);
  });
});

describe("Sidebar resize handle", () => {
  function setUp() {
    // jsdom lays nothing out: a 1400 px window with the sidebar 200 px wide at its left edge.
    Object.defineProperty(frame, "clientWidth", { value: 1400 });
    render();
    nav().getBoundingClientRect = () => ({ left: 0, right: 200, width: 200 }) as DOMRect;
    return frame.querySelector<HTMLElement>('[role="separator"]')!;
  }
  const prefs = () => useApp.getState().prefs;

  it("follows the pointer and keeps the width it is let go at", () => {
    const handle = setUp();
    fire(handle, "pointerdown", { button: 0, clientX: 201 });
    fire(window, "pointermove", { clientX: 261 });
    expect(useSidebar.getState().dragWidth).toBe(260);
    fire(window, "pointermove", { clientX: 900 });
    expect(useSidebar.getState().dragWidth).toBe(320);
    fire(window, "pointerup", { clientX: 900 });
    expect(useSidebar.getState().dragWidth).toBeNull();
    expect(prefs()).toMatchObject({ sidebar_width: 320, sidebar_collapsed: false });
  });

  it("folds away past the snap point, and comes back at the narrowest width", () => {
    const handle = setUp();
    fire(handle, "pointerdown", { button: 0, clientX: 200 });
    fire(window, "pointermove", { clientX: 120 });
    expect(useSidebar.getState().dragWidth).toBe(SIDEBAR_MIN_WIDTH);
    fire(window, "pointermove", { clientX: 40 });
    expect(useSidebar.getState().dragWidth).toBe(0);
    fire(window, "pointermove", { clientX: 100 });
    expect(useSidebar.getState().dragWidth).toBe(SIDEBAR_MIN_WIDTH);
    fire(window, "pointermove", { clientX: 40 });
    fire(window, "pointerup", { clientX: 40 });
    expect(useSidebar.getState().dragWidth).toBeNull();
    expect(prefs()).toMatchObject({ sidebar_width: 200, sidebar_collapsed: true });
  });

  it("changes nothing for a press without a move, and goes back to the default width on a double click", () => {
    useApp.setState((s) => ({ prefs: { ...s.prefs, sidebar_width: 260 } }));
    const handle = setUp();
    fire(handle, "pointerdown", { button: 0, clientX: 260 });
    fire(window, "pointerup", { clientX: 260 });
    expect(useSidebar.getState().dragWidth).toBeNull();
    expect(prefs().sidebar_width).toBe(260);
    fire(handle, "dblclick");
    expect(prefs().sidebar_width).toBe(200);
  });
});
