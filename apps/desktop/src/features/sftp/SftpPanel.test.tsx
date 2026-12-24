import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileEntry, FileStat } from "@/ipc/types";

type NativeDrop = (event: { payload: { type: "drop"; paths: string[]; position: { x: number; y: number } } }) => void;

const backend = vi.hoisted(() => ({
  locked: false,
  homes: 0,
  lists: [] as string[],
  list: vi.fn<(dir: string) => Promise<FileEntry[]>>(),
  stats: [] as string[],
  stat: vi.fn<(dir: string) => Promise<FileStat | null>>(),
  uploads: [] as string[],
  removed: [] as string[],
  downloads: [] as string[],
  renamed: [] as string[],
  made: [] as string[],
  tauri: false,
  nativeDrop: null as NativeDrop | null,
}));

vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  const calls: Record<string, (...args: never[]) => Promise<unknown>> = {
    // Rust refuses every SFTP command behind the lock screen.
    sftp_home: async () => {
      backend.homes++;
      if (backend.locked) throw actual.appError("locked", "the vault is locked");
      return "/home/me";
    },
    sftp_list: async (_session: string, dir: string) => {
      backend.lists.push(dir);
      if (backend.locked) throw actual.appError("locked", "the vault is locked");
      const [stat, entries] = await Promise.all([backend.stat(dir).catch(() => null), backend.list(dir)]);
      return { entries, stat };
    },
    sftp_stat: async (_session: string, dir: string) => {
      backend.stats.push(dir);
      if (backend.locked) throw actual.appError("locked", "the vault is locked");
      return backend.stat(dir);
    },
    sftp_upload: async (_session: string, path: string) => {
      backend.uploads.push(path);
      return "transfer";
    },
    sftp_remove: async (_session: string, path: string) => {
      backend.removed.push(path);
      return null;
    },
    sftp_download_into: async (_session: string, path: string, dir: string) => {
      backend.downloads.push(`${dir}: ${path}`);
      return "transfer";
    },
    sftp_rename: async (_session: string, from: string, to: string) => {
      backend.renamed.push(`${from} -> ${to}`);
      return null;
    },
    sftp_mkdir: async (_session: string, path: string) => {
      backend.made.push(path);
      return null;
    },
  };
  return {
    ...actual,
    isTauri: () => backend.tauri,
    api: new Proxy(calls, { get: (target, name: string) => target[name] ?? (async () => () => {}) }),
  };
});

// In the app, the webview hands over the paths of a drop anywhere on the window.
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: NativeDrop) => {
      backend.nativeDrop = handler;
      return () => {
        if (backend.nativeDrop === handler) backend.nativeDrop = null;
      };
    },
  }),
}));
// Every render of a file row looks up its icon, so the calls count row renders.
const icons = vi.hoisted(() => ({ fileIcon: vi.fn<(entry: FileEntry) => unknown>() }));
vi.mock("./fileIcon", async (importActual) => {
  const actual = await importActual<typeof import("./fileIcon")>();
  icons.fileIcon.mockImplementation(actual.fileIcon);
  return { ...actual, fileIcon: icons.fileIcon };
});
// jsdom lays nothing out, so every drop counts as one on the panel.
vi.mock("@/lib/dropPoint", () => ({ isDropInside: () => true }));

// Without Tauri, drops come as HTML5 events. The app store follows the system theme from its
// first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { ConfirmHost, ToastHost } = await import("@hatoba/ui");
const { useApp } = await import("@/app/store");
const { useTransfers } = await import("@/session/transfers");
const { t } = await import("@/i18n");
const { SftpPanel } = await import("./SftpPanel");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
const home = "/home/me";
const src = `${home}/src`;

function folders(...names: string[]): FileEntry[] {
  const folder = { is_dir: true, is_symlink: false, size: 0, modified: null, permissions: "drwxr-xr-x" };
  return names.map((name) => ({ ...folder, name, path: `${home}/${name}` }));
}

beforeEach(() => {
  backend.locked = false;
  backend.homes = 0;
  backend.lists = [];
  backend.list.mockReset().mockImplementation(async (dir) => (dir === home ? folders("src", "test") : []));
  backend.stats = [];
  backend.stat.mockReset().mockResolvedValue({ is_dir: true, size: 0, modified: 1000 });
  backend.tauri = false;
  backend.nativeDrop = null;
  backend.uploads = [];
  backend.removed = [];
  backend.downloads = [];
  backend.renamed = [];
  backend.made = [];
  useApp.setState({ phase: "unlocked" });
  useTransfers.setState({ items: [] });
  // jsdom lays nothing out, so a drag finds no folder under the pointer unless a test puts one there.
  document.elementFromPoint = () => null;
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  vi.useRealTimers();
});

async function render(sessionId = "s1") {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <>
        <SftpPanel tabId="tab" sessionId={sessionId} hostId="h1" hostName="web" active />
        <ConfirmHost />
        <ToastHost />
      </>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

async function setLocked(locked: boolean) {
  backend.locked = locked;
  await act(async () => useApp.setState({ phase: locked ? "locked" : "unlocked" }));
}

async function drop(host: HTMLElement, name: string) {
  const event = new Event("drop", { bubbles: true, cancelable: true });
  Object.defineProperty(event, "dataTransfer", { value: { files: [{ name }], types: ["Files"] } });
  await act(async () => void host.firstElementChild!.dispatchEvent(event));
}

async function press(target: Element, key: string, isComposing = false) {
  await act(async () => void target.dispatchEvent(new KeyboardEvent("keydown", { key, isComposing, bubbles: true })));
}

async function chord(target: Element, key: string, keys: KeyboardEventInit) {
  await act(async () => void target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, ...keys })));
}

describe("SftpPanel keyboard navigation", () => {
  it("reveals the keyboard selection at the nearest edge, including the first and last row", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    const [first, last] = list.querySelectorAll<HTMLElement>('[role="option"]');
    first.scrollIntoView = vi.fn();
    last.scrollIntoView = vi.fn();

    await act(async () => first.click());
    expect(first.scrollIntoView).not.toHaveBeenCalled();
    await press(list, "ArrowDown", true);
    expect(last.scrollIntoView).not.toHaveBeenCalled();
    await press(list, "ArrowDown");
    expect(last.getAttribute("aria-selected")).toBe("true");
    expect(last.scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    await press(list, "ArrowDown");
    expect(last.getAttribute("aria-selected")).toBe("true");
    await press(list, "ArrowUp");
    await press(list, "ArrowUp");
    expect(first.scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(first.getAttribute("aria-selected")).toBe("true");
    await press(list, "Enter");
    expect(backend.lists.at(-1)).toBe("/home/me/src");
  });

  it("leaves arrows and IME input to the rename field", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    const row = list.querySelector<HTMLElement>('[role="option"]')!;
    row.scrollIntoView = vi.fn();
    await press(list, "ArrowDown");
    await press(list, "F2");
    const input = row.querySelector("input")!;
    expect(document.activeElement).toBe(input);
    await press(input, "ArrowDown");
    await press(input, "Enter", true);
    expect(document.activeElement).toBe(input);
    expect(row.getAttribute("aria-selected")).toBe("true");
    expect(row.scrollIntoView).toHaveBeenCalledTimes(1);
  });
});

describe("SftpPanel row renders", () => {
  const renderedRows = () => icons.fileIcon.mock.calls.map(([entry]) => entry.name);

  it("re-renders only the rows whose selection or rename state changed", async () => {
    const names = Array.from({ length: 50 }, (_, i) => `dir${i}`);
    backend.list.mockImplementation(async (dir) => (dir === home ? folders(...names) : []));
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    const rows = list.querySelectorAll<HTMLElement>('[role="option"]');
    rows.forEach((row) => (row.scrollIntoView = vi.fn()));

    icons.fileIcon.mockClear();
    await press(list, "ArrowDown");
    expect(renderedRows()).toEqual([names[0]]);

    icons.fileIcon.mockClear();
    await press(list, "ArrowDown");
    expect(renderedRows().sort()).toEqual([names[0], names[1]].sort());
    expect(list.querySelector('[aria-selected="true"]')).toBe(rows[1]);

    // The menu re-renders the panel, but the right-clicked row was already selected.
    icons.fileIcon.mockClear();
    await act(async () => void rows[1].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    expect(renderedRows()).toEqual([]);
    const renameItem = [...document.querySelectorAll('[role="menuitem"]')].find(
      (el) => el.textContent === t("sftp.menu.rename"),
    ) as HTMLElement;
    await act(async () => renameItem.click());
    expect(renderedRows()).toEqual([names[1]]);
    expect(document.activeElement).toBe(rows[1].querySelector("input"));

    icons.fileIcon.mockClear();
    await press(rows[1].querySelector("input")!, "Escape");
    expect(renderedRows()).toEqual([names[1]]);
    expect(rows[1].querySelector("input")).toBeNull();
    await openFolder(host, 1);
    expect(backend.lists.at(-1)).toBe(`${home}/${names[1]}`);
  });
});

function files(...names: string[]): FileEntry[] {
  const file = { is_dir: false, is_symlink: false, size: 10, modified: null, permissions: "-rw-r--r--" };
  return names.map((name) => ({ ...file, name, path: `${home}/${name}` }));
}

const rowsOf = (host: HTMLElement) => [...host.querySelectorAll<HTMLElement>('[role="option"]')];
// A row's tooltip starts with its name.
const selectedNames = (host: HTMLElement) =>
  rowsOf(host)
    .filter((row) => row.getAttribute("aria-selected") === "true")
    .map((row) => row.title.split("\n")[0]);

async function clickRow(host: HTMLElement, index: number, keys: MouseEventInit = {}) {
  await act(async () => void rowsOf(host)[index].dispatchEvent(new MouseEvent("click", { bubbles: true, ...keys })));
}

async function rightClickRow(host: HTMLElement, index: number) {
  await act(async () => void rowsOf(host)[index].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
}

const menuItem = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((el) => el.textContent === label);

describe("SftpPanel multiple selection", () => {
  beforeEach(() => {
    backend.list.mockImplementation(async (dir) =>
      dir === home ? [...folders("src"), ...files("a.log", "b.log", "c.log")] : [],
    );
    // jsdom has no scrollIntoView, which the keyboard selection calls.
    Element.prototype.scrollIntoView = vi.fn();
  });
  afterEach(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });

  it("adds rows with Ctrl+click, takes ranges with Shift, and selects all or none from the keyboard", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    expect(list.getAttribute("aria-multiselectable")).toBe("true");

    await clickRow(host, 1);
    await clickRow(host, 3, { ctrlKey: true });
    expect(selectedNames(host)).toEqual(["a.log", "c.log"]);
    await clickRow(host, 3, { ctrlKey: true });
    expect(selectedNames(host)).toEqual(["a.log"]);
    await clickRow(host, 1);
    await clickRow(host, 3, { shiftKey: true });
    expect(selectedNames(host)).toEqual(["a.log", "b.log", "c.log"]);
    await clickRow(host, 2);
    await chord(list, "ArrowUp", { shiftKey: true });
    await chord(list, "ArrowUp", { shiftKey: true });
    expect(selectedNames(host)).toEqual(["src", "a.log", "b.log"]);

    await chord(list, "a", { ctrlKey: true });
    expect(selectedNames(host)).toEqual(["src", "a.log", "b.log", "c.log"]);
    await press(list, "Escape");
    expect(selectedNames(host)).toEqual([]);
  });

  it("deletes the selection after one confirmation", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    await clickRow(host, 1);
    await clickRow(host, 2, { ctrlKey: true });
    await press(list, "Delete");
    expect(document.body.textContent).toContain(t("sftp.delete.titleMany", { n: 2 }));
    expect(document.body.textContent).toContain(t("sftp.delete.files"));
    const cancel = [...document.querySelectorAll("button")].find((el) => el.textContent === t("btn.cancel"))!;
    await act(async () => cancel.click());

    await clickRow(host, 0, { ctrlKey: true });
    await press(list, "Delete");
    expect(document.body.textContent).toContain(t("sftp.delete.titleMany", { n: 3 }));
    expect(document.body.textContent).toContain(t("sftp.delete.items"));
    const confirmDelete = [...document.querySelectorAll("button")].find((el) => el.textContent === t("btn.delete"))!;
    await act(async () => confirmDelete.click());
    await vi.waitFor(() => expect(backend.removed).toEqual([`${home}/src`, `${home}/a.log`, `${home}/b.log`]));
  });

  it("keeps several rows selected for their menu and downloads the files into one folder", async () => {
    const host = await render();
    await clickRow(host, 1);
    await clickRow(host, 3, { shiftKey: true });
    await rightClickRow(host, 2);
    expect(selectedNames(host)).toEqual(["a.log", "b.log", "c.log"]);
    expect(menuItem(t("sftp.menu.rename"))).toBeUndefined();
    await act(async () => menuItem(t("sftp.menu.download"))!.click());
    await vi.waitFor(() =>
      expect(backend.downloads).toEqual([
        `Downloads: ${home}/a.log`,
        `Downloads: ${home}/b.log`,
        `Downloads: ${home}/c.log`,
      ]),
    );

    // Folders have no download, and a row outside the selection takes the menu alone.
    await clickRow(host, 0, { ctrlKey: true });
    await rightClickRow(host, 1);
    expect(menuItem(t("sftp.menu.download"))).toBeUndefined();
    expect(menuItem(t("sftp.menu.delete"))).toBeDefined();
    await clickRow(host, 1);
    await clickRow(host, 2, { ctrlKey: true });
    await rightClickRow(host, 3);
    expect(selectedNames(host)).toEqual(["c.log"]);
    expect(menuItem(t("sftp.menu.rename"))).toBeDefined();
  });

  it("leaves the keys to an open menu", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    await clickRow(host, 1);
    await clickRow(host, 2, { ctrlKey: true });
    await rightClickRow(host, 2);
    await press(list, "ArrowDown");
    expect(selectedNames(host)).toEqual(["a.log", "b.log"]);
    await press(list, "Enter");
    expect(menuItem(t("sftp.menu.download"))).toBeUndefined();
    await vi.waitFor(() => expect(backend.downloads).toEqual([`Downloads: ${home}/a.log`, `Downloads: ${home}/b.log`]));
  });

  it("closes its menu when its tab is hidden", async () => {
    const { host, setActive } = await renderPanel();
    await rightClickRow(host, 1);
    expect(menuItem(t("sftp.menu.download"))).toBeDefined();
    await setActive(false);
    expect(document.querySelector('[role="menu"]')).toBeNull();
  });

  it("uses ⌘ on macOS, where ⌘⌫ deletes the selection", async () => {
    const info = useApp.getState().info;
    useApp.setState({ info: { ...info, platform: "macos" } });
    try {
      const host = await render();
      const list = host.querySelector('[role="listbox"]')!;
      await clickRow(host, 1);
      await clickRow(host, 2, { metaKey: true });
      expect(selectedNames(host)).toEqual(["a.log", "b.log"]);
      await chord(list, "Backspace", { metaKey: true });
      expect(document.body.textContent).toContain(t("sftp.delete.titleMany", { n: 2 }));
      expect(backend.lists).toEqual([home]);
    } finally {
      useApp.setState({ info });
    }
  });
});

/**
 * jsdom lays nothing out: here the list is at the window's top left, `height` tall, and its rows are 32 px tall from
 * y = 40.
 */
function layOut(host: HTMLElement, height = 400) {
  const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
  list.getBoundingClientRect = () => ({ left: 0, top: 0, right: 300, bottom: height, width: 300, height }) as DOMRect;
  Object.defineProperty(list, "clientWidth", { configurable: true, value: 300 });
  Object.defineProperty(list, "clientHeight", { configurable: true, value: height });
  rowsOf(host).forEach((row, i) => {
    const top = 40 + i * 32;
    row.getBoundingClientRect = () =>
      ({ left: 6, top, right: 294, bottom: top + 32, width: 288, height: 32 }) as DOMRect;
  });
  return list;
}

function pointerEvent(type: string, y: number, keys: MouseEventInit = {}) {
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: 200, clientY: y, ...keys });
  Object.defineProperty(e, "pointerId", { value: 1 });
  return e;
}

async function pointer(target: EventTarget, type: string, y: number, keys: MouseEventInit = {}) {
  await act(async () => void target.dispatchEvent(pointerEvent(type, y, keys)));
}

/** Lets go at `y` with the click on `on` that a browser sends in the same task, before the drag's swallow of it
    times out. */
async function release(on: Element, y: number, keys: MouseEventInit = {}) {
  await act(async () => {
    window.dispatchEvent(pointerEvent("pointerup", y));
    on.dispatchEvent(new MouseEvent("click", { bubbles: true, ...keys }));
  });
}

/** Presses `from` at `y`, drags to `to`, and lets go with the click that follows. */
async function drawBox(from: Element, y: number, to: number, keys: MouseEventInit = {}) {
  await pointer(from, "pointerdown", y, keys);
  await pointer(window, "pointermove", to);
  await release(from, to, keys);
  await settle();
}

const besideName = (host: HTMLElement, index: number) => rowsOf(host)[index].children[1];

describe("SftpPanel selection box", () => {
  beforeEach(() => {
    backend.list.mockImplementation(async (dir) =>
      dir === home ? [...folders("src"), ...files("a.log", "b.log", "c.log")] : [],
    );
    Element.prototype.scrollIntoView = vi.fn();
  });
  afterEach(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });

  it("selects the rows it touches, from the empty area or beside a row's name", async () => {
    const host = await render();
    const list = layOut(host);
    await clickRow(host, 3);

    await pointer(list, "pointerdown", 50);
    await pointer(window, "pointermove", 90);
    expect(selectedNames(host)).toEqual(["src", "a.log"]);
    expect(list.querySelector(":scope > [aria-hidden]")).not.toBeNull();
    await release(list, 90);
    await settle();
    expect(selectedNames(host)).toEqual(["src", "a.log"]);
    expect(list.querySelector(":scope > [aria-hidden]")).toBeNull();

    // Drawn upward from beside a row's name, and the release's click on the row doesn't pick it alone.
    await drawBox(besideName(host, 2), 120, 80);
    expect(selectedNames(host)).toEqual(["a.log", "b.log"]);

    // A press on a name drags the file instead: it draws no box, the row it carries becomes the selection, and its
    // release beside the row, which clicks the list, keeps that.
    const name = rowsOf(host)[0].querySelector("i + span")!;
    await act(async () => void name.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })));
    await pointer(name, "pointerdown", 50);
    await pointer(window, "pointermove", 150);
    expect(list.querySelector(":scope > [aria-hidden]")).toBeNull();
    await release(list, 150);
    expect(selectedNames(host)).toEqual(["src"]);
    await clickRow(host, 1);
    await clickRow(host, 2, { shiftKey: true });
    await drawBox(name, 50, 150);
    expect(selectedNames(host)).toEqual(["src"]);

    // A press that doesn't move stays a click, and a click on the empty area selects none.
    await drawBox(besideName(host, 3), 150, 152);
    expect(selectedNames(host)).toEqual(["c.log"]);
    await act(async () => void list.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })));
    await act(async () => list.click());
    expect(selectedNames(host)).toEqual([]);
  });

  it("adds rows with Shift and switches them with Ctrl, and the keys go on from the box", async () => {
    const host = await render();
    const list = layOut(host);
    await clickRow(host, 3);
    await drawBox(list, 50, 90, { shiftKey: true });
    expect(selectedNames(host)).toEqual(["src", "a.log", "c.log"]);
    await drawBox(besideName(host, 1), 80, 120, { ctrlKey: true });
    expect(selectedNames(host)).toEqual(["src", "b.log", "c.log"]);

    await press(list, "Delete");
    expect(document.body.textContent).toContain(t("sftp.delete.titleMany", { n: 3 }));
    const cancel = [...document.querySelectorAll("button")].find((el) => el.textContent === t("btn.cancel"))!;
    await act(async () => cancel.click());

    // The last row boxed is the focused row and the anchor.
    await drawBox(list, 50, 90);
    await chord(list, "ArrowDown", { shiftKey: true });
    expect(selectedNames(host)).toEqual(["a.log", "b.log"]);
    await press(list, "ArrowDown");
    await press(list, "ArrowDown");
    expect(selectedNames(host)).toEqual(["c.log"]);
  });

  it("puts the selection and the Shift anchor back on Escape, and the release then does nothing", async () => {
    const host = await render();
    const list = layOut(host);
    await clickRow(host, 3);
    await clickRow(host, 1, { shiftKey: true });
    await pointer(list, "pointerdown", 50);
    await pointer(window, "pointermove", 140);
    expect(selectedNames(host)).toEqual(["src", "a.log", "b.log", "c.log"]);
    await press(list, "Escape");
    expect(selectedNames(host)).toEqual(["a.log", "b.log", "c.log"]);
    expect(list.querySelector(":scope > [aria-hidden]")).toBeNull();
    await pointer(window, "pointermove", 60);
    await release(list, 60);
    await settle();
    expect(selectedNames(host)).toEqual(["a.log", "b.log", "c.log"]);
    // The range still runs from the row clicked first.
    await clickRow(host, 0, { shiftKey: true });
    expect(selectedNames(host)).toEqual(["src", "a.log", "b.log", "c.log"]);
  });

  it("selects only rows that have shown when the pointer passes the list's edge", async () => {
    // Stops the list scrolling at the edge, so only the box is measured.
    const frame = vi.spyOn(window, "requestAnimationFrame").mockReturnValue(0);
    try {
      const host = await render();
      // The list shows its first row and part of the second; the pointer goes on to the panel below it.
      const list = layOut(host, 100);
      await pointer(list, "pointerdown", 50);
      await pointer(window, "pointermove", 160);
      expect(selectedNames(host)).toEqual(["src", "a.log"]);
      await pointer(window, "pointerup", 160);
    } finally {
      frame.mockRestore();
    }
  });

  it("uses ⌘ on macOS to switch rows", async () => {
    const info = useApp.getState().info;
    useApp.setState({ info: { ...info, platform: "macos" } });
    try {
      const host = await render();
      const list = layOut(host);
      await clickRow(host, 0);
      await drawBox(list, 50, 90, { metaKey: true });
      expect(selectedNames(host)).toEqual(["a.log"]);
    } finally {
      useApp.setState({ info });
    }
  });
});

describe("SftpPanel moving files", () => {
  const absent = (paths: string[]) => async (path: string) =>
    paths.includes(path) ? null : { is_dir: true, size: 0, modified: 1000 };

  beforeEach(() => {
    backend.list.mockImplementation(async (dir) =>
      dir === home ? [...folders("src", "test"), ...files("a.log", "b.log")] : [],
    );
    backend.stat.mockImplementation(absent([`${src}/a.log`, `${src}/b.log`, "/home/src"]));
    Element.prototype.scrollIntoView = vi.fn();
  });
  afterEach(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });

  /** Puts `target` under the pointer, wherever it is. */
  const under = (target: Element | null) => {
    document.elementFromPoint = () => target;
  };
  const nameOf = (host: HTMLElement, index: number) => rowsOf(host)[index].querySelector("i + span")!;
  const ghost = () => document.querySelector("body > [data-stack]");

  it("moves the selected files onto the folder they are let go on", async () => {
    const host = await render();
    layOut(host);
    await clickRow(host, 2);
    await clickRow(host, 3, { ctrlKey: true });
    const folder = rowsOf(host)[0];

    await pointer(nameOf(host, 3), "pointerdown", 150);
    under(folder);
    await pointer(window, "pointermove", 60);
    expect(folder.hasAttribute("data-drop-target")).toBe(true);
    expect(host.querySelectorAll("[data-dragging]")).toHaveLength(2);
    expect(ghost()?.textContent).toContain("2");
    await pointer(window, "pointerup", 60);
    await settle();

    expect(backend.renamed).toEqual([`${home}/a.log -> ${src}/a.log`, `${home}/b.log -> ${src}/b.log`]);
    expect(ghost()).toBeNull();
    expect(host.querySelector("[data-dragging], [data-drop-target]")).toBeNull();
  });

  it("carries a row from outside the selection alone, into a folder in the path bar", async () => {
    const host = await render();
    layOut(host);
    await clickRow(host, 2);
    await pointer(nameOf(host, 0), "pointerdown", 50);
    // Not into itself, nor onto a file.
    under(rowsOf(host)[0]);
    await pointer(window, "pointermove", 60);
    expect(selectedNames(host)).toEqual(["src"]);
    expect(host.querySelector("[data-drop-target]")).toBeNull();
    under(rowsOf(host)[2]);
    await pointer(window, "pointermove", 110);
    expect(host.querySelector("[data-drop-target]")).toBeNull();

    const parent = [...host.querySelectorAll("button")].find((el) => el.textContent === "home")!;
    under(parent);
    await pointer(window, "pointermove", 0);
    expect(parent.hasAttribute("data-drop-target")).toBe(true);
    await pointer(window, "pointerup", 0);
    await settle();
    expect(backend.renamed).toEqual([`${home}/src -> /home/src`]);
  });

  it("leaves a name the folder already has where it is, and says so", async () => {
    backend.stat.mockImplementation(absent(["/b.log"]));
    const host = await render();
    layOut(host);
    await clickRow(host, 2);
    await clickRow(host, 3, { ctrlKey: true });
    await pointer(nameOf(host, 2), "pointerdown", 120);
    under([...host.querySelectorAll("button")].find((el) => el.textContent === "/")!);
    await pointer(window, "pointermove", 0);
    await pointer(window, "pointerup", 0);
    await settle();

    expect(backend.renamed).toEqual([`${home}/b.log -> /b.log`]);
    expect(document.body.textContent).toContain(t("sftp.move.taken", { name: "a.log", folder: "/" }));
  });

  it("takes no folder from outside the panel", async () => {
    const host = await render();
    layOut(host);
    const elsewhere = document.createElement("div");
    elsewhere.setAttribute("data-drop", "/tmp");
    document.body.append(elsewhere);
    await pointer(nameOf(host, 2), "pointerdown", 120);
    under(elsewhere);
    await pointer(window, "pointermove", 60);
    await pointer(window, "pointerup", 60);
    await settle();
    elsewhere.remove();
    expect(backend.renamed).toEqual([]);
  });

  it("moves nothing after Escape", async () => {
    const host = await render();
    const list = layOut(host);
    await pointer(nameOf(host, 2), "pointerdown", 120);
    under(rowsOf(host)[0]);
    await pointer(window, "pointermove", 60);
    await press(list, "Escape");
    expect(ghost()).toBeNull();
    await pointer(window, "pointerup", 60);
    await settle();
    expect(backend.renamed).toEqual([]);
  });
});

async function type(input: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

/** Lets a rename or a new folder finish and the folder list again. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

/** A keydown that repeats while the key is held. */
async function hold(target: Element, key: string) {
  await act(async () => void target.dispatchEvent(new KeyboardEvent("keydown", { key, repeat: true, bubbles: true })));
}

describe("SftpPanel name fields", () => {
  const listing = (...names: string[]) => [...folders("src"), ...files(...names)];
  let reveal = vi.fn();
  beforeEach(() => {
    backend.list.mockImplementation(async (dir) => (dir === home ? listing("a.log", "b.log", "c.log") : []));
    // jsdom has no scrollIntoView, which the keyboard selection calls.
    reveal = vi.fn();
    Element.prototype.scrollIntoView = reveal;
  });
  afterEach(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });

  it("gives the focus back to the list after a rename with F2, and the keys go on from the renamed row", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    await clickRow(host, 1);
    await press(list, "F2");
    const input = rowsOf(host)[1].querySelector("input")!;
    expect(document.activeElement).toBe(input);
    await type(input, "d.log");
    backend.list.mockResolvedValueOnce(listing("b.log", "c.log", "d.log"));
    await press(input, "Enter");
    expect(document.activeElement).toBe(list);
    await settle();
    expect(backend.renamed).toEqual([`${home}/a.log -> ${home}/d.log`]);
    expect(selectedNames(host)).toEqual(["d.log"]);
    // It now sorts last, and shows there.
    expect(reveal.mock.contexts.at(-1)).toBe(rowsOf(host)[3]);
    await press(list, "ArrowUp");
    expect(selectedNames(host)).toEqual(["c.log"]);
  });

  it("gives the focus back to the list after Escape in a rename from the row's menu", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    // A press on a row focuses the list.
    list.focus();
    await rightClickRow(host, 2);
    await act(async () => menuItem(t("sftp.menu.rename"))!.click());
    const input = rowsOf(host)[2].querySelector("input")!;
    expect(document.activeElement).toBe(input);
    await type(input, "x.log");
    await press(input, "Escape");
    expect(document.activeElement).toBe(list);
    expect(selectedNames(host)).toEqual(["b.log"]);
    await press(list, "ArrowDown");
    expect(selectedNames(host)).toEqual(["c.log"]);
    await settle();
    expect(backend.renamed).toEqual([]);
  });

  it("selects a new folder named with Enter, with the focus back on the list", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    await clickRow(host, 3);
    await act(async () =>
      host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.newFolder")}"]`)!.click(),
    );
    const input = list.querySelector("input")!;
    expect(document.activeElement).toBe(input);
    await type(input, "logs");
    backend.list.mockResolvedValueOnce([...folders("logs"), ...listing("a.log", "b.log", "c.log")]);
    await press(input, "Enter");
    expect(document.activeElement).toBe(list);
    await settle();
    expect(backend.made).toEqual([`${home}/logs`]);
    expect(selectedNames(host)).toEqual(["logs"]);
    await press(list, "ArrowDown");
    expect(selectedNames(host)).toEqual(["src"]);
  });

  it("leaves the focus where it went when it leaves the field", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const refresh = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.refresh")}"]`)!;
    await clickRow(host, 1);
    await press(list, "F2");
    await type(rowsOf(host)[1].querySelector("input")!, "d.log");
    backend.list.mockResolvedValueOnce(listing("b.log", "c.log", "d.log"));
    await act(async () => refresh.focus());
    await settle();
    expect(backend.renamed).toEqual([`${home}/a.log -> ${home}/d.log`]);
    expect(document.activeElement).toBe(refresh);
    // The renamed row keeps the selection, but a new folder doesn't take it.
    expect(selectedNames(host)).toEqual(["d.log"]);

    await act(async () =>
      host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.newFolder")}"]`)!.click(),
    );
    await type(list.querySelector("input")!, "logs");
    backend.list.mockResolvedValueOnce([...folders("logs"), ...listing("b.log", "c.log", "d.log")]);
    await act(async () => refresh.focus());
    await settle();
    expect(backend.made).toEqual([`${home}/logs`]);
    expect(document.activeElement).toBe(refresh);
    expect(selectedNames(host)).toEqual(["d.log"]);
  });

  it("acts once on a held Enter or Escape that closed the field", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    await clickRow(host, 0);
    await press(list, "F2");
    await press(rowsOf(host)[0].querySelector("input")!, "Enter");
    expect(document.activeElement).toBe(list);
    await hold(list, "Enter");
    await hold(list, "Escape");
    expect(backend.lists).not.toContain(`${home}/src`);
    expect(selectedNames(host)).toEqual(["src"]);
    await press(list, "Enter");
    expect(backend.lists.at(-1)).toBe(`${home}/src`);
  });
});

function holdListing() {
  let finish!: (entries: FileEntry[]) => void;
  const listing = new Promise<FileEntry[]>((resolve) => {
    finish = resolve;
  });
  backend.list.mockReturnValueOnce(listing);
  return async (entries: FileEntry[] = []) => act(async () => finish(entries));
}

async function openFolder(host: HTMLElement, index = 0) {
  const row = host.querySelectorAll('[role="option"]')[index];
  await act(async () => void row.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })));
}

function uploadDone(name: string, dir = home, sessionId = "s1") {
  act(() =>
    useTransfers.getState().handle({
      transfer_id: name,
      session_id: sessionId,
      direction: "upload",
      name,
      uploaded_path: `${dir}/${name}`,
      bytes: 1,
      total: 1,
      bytes_per_sec: 0,
      state: "done",
      error: null,
    }),
  );
}

async function advance(ms = 200) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

describe("SftpPanel folder changes", () => {
  it("opens another folder at its top", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    list.scrollTop = 120;
    await openFolder(host);
    expect(host.querySelector(`[title="${src}"]`)).not.toBeNull();
    expect(list.scrollTop).toBe(0);
  });

  it("selects and shows the folder it came from after going up", async () => {
    // jsdom has no scrollIntoView, and the rows of the parent folder do not exist yet.
    const reveal = vi.fn();
    Element.prototype.scrollIntoView = reveal;
    try {
      const host = await render();
      const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
      await openFolder(host, 1);
      list.scrollTop = 120;
      await press(list, "Backspace");
      const selected = list.querySelector('[aria-selected="true"]');
      expect(selected?.textContent).toContain("test");
      expect(list.scrollTop).toBe(0);
      expect(reveal).toHaveBeenCalledExactlyOnceWith({ block: "nearest" });
      expect(reveal.mock.contexts).toEqual([selected]);
    } finally {
      delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    }
  });

  it("opens a folder above the open one from the path bar", async () => {
    const host = await render();
    await openFolder(host);
    const crumb = [...host.querySelectorAll("button")].find((el) => el.textContent === "home")!;
    await act(async () => crumb.click());
    expect(backend.lists.at(-1)).toBe("/home");
    expect(host.querySelector('[title="/home"]')).not.toBeNull();
  });
});

describe("SftpPanel refresh after uploads", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  it("lets a slow navigation finish without refreshing the parent", async () => {
    const host = await render();
    const finish = holdListing();
    await openFolder(host);
    uploadDone("one");
    await advance(32);
    uploadDone("two");
    await advance();
    await finish();
    await advance();
    expect(backend.lists).toEqual([home, src]);
    expect(host.querySelector(`[title="${src}"]`)).not.toBeNull();
  });

  it("refreshes only the latest destination when it changed during navigation", async () => {
    const host = await render();
    const first = holdListing();
    await openFolder(host);
    const second = holdListing();
    await openFolder(host, 1);
    const test = `${home}/test`;
    uploadDone("one", src);
    uploadDone("two", test);
    uploadDone("three", test);
    await advance();
    expect(backend.lists).toEqual([home, src, test]);
    await second();
    await first();
    await advance();
    expect(backend.lists).toEqual([home, src, test, test]);
    expect(host.querySelector(`[title="${test}"]`)).not.toBeNull();
  });

  it("coalesces uploads and keeps the selected row and rename draft through a reorder", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const row = list.querySelector<HTMLElement>('[role="option"]')!;
    row.scrollIntoView = vi.fn();
    await act(async () => row.click());
    await press(list, "F2");
    const input = row.querySelector("input")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "draft");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    list.scrollTop = 100;
    backend.list.mockResolvedValueOnce(folders("a", "src", "test"));
    uploadDone("one");
    await advance(32);
    uploadDone("two");
    await advance();
    expect(backend.lists).toEqual([home, home]);
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe("draft");
    expect(list.querySelector('[aria-selected="true"]')).toBe(row);
    expect(list.scrollTop).toBe(100);
    expect(row.scrollIntoView).not.toHaveBeenCalled();
  });

  it("preserves a failed navigation and retries the requested folder after the parent refreshes", async () => {
    const host = await render();
    const stale = holdListing();
    uploadDone("one");
    await advance();
    backend.list.mockRejectedValueOnce(new Error("denied"));
    await openFolder(host);
    await stale();
    await advance();
    expect(backend.lists).toEqual([home, home, src, home]);
    expect(host.querySelectorAll('[role="option"]')).toHaveLength(2);
    const retry = [...host.querySelectorAll("button")].find((el) => el.textContent === t("btn.retry"))!;
    await act(async () => retry.click());
    expect(backend.lists.at(-1)).toBe(src);
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
  });

  it("keeps a new folder input and clears a selection that no longer exists", async () => {
    const host = await render();
    const list = host.querySelector('[role="listbox"]')!;
    const first = list.querySelector<HTMLElement>('[role="option"]')!;
    await act(async () => first.click());
    const create = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.newFolder")}"]`)!;
    await act(async () => create.click());
    const input = list.querySelector("input")!;
    backend.list.mockResolvedValueOnce(folders("test"));
    uploadDone("one");
    await advance();
    expect(document.activeElement).toBe(input);
    uploadDone("two");
    await advance();
    expect(list.querySelector('[aria-selected="true"]')).toBeNull();
    expect(document.activeElement).toBe(input);
  });

  it("ignores a pre-lock result and reopens the requested folder after unlocking", async () => {
    const host = await render();
    const finish = holdListing();
    await openFolder(host);
    await setLocked(true);
    uploadDone("one");
    await finish();
    await advance();
    expect(host.querySelector(`[title="${home}"]`)).not.toBeNull();
    expect(backend.lists).toEqual([home, src]);
    await setLocked(false);
    await advance();
    expect(backend.lists).toEqual([home, src, src]);
    expect(host.querySelector(`[title="${src}"]`)).not.toBeNull();
  });

  it("waits for unlock to refresh an upload that finished behind the lock screen", async () => {
    await render();
    await setLocked(true);
    uploadDone("one");
    await advance();
    expect(backend.lists).toEqual([home]);
    await setLocked(false);
    await advance();
    expect(backend.lists).toEqual([home, home]);
  });

  it("drops queued work on reconnect and ignores other sessions and directories", async () => {
    await render();
    uploadDone("one");
    act(() => unmount!());
    await render("s2");
    uploadDone("two", home, "s1");
    uploadDone("three", src, "s2");
    await advance();
    expect(backend.lists).toEqual([home, home]);
  });
});

describe("SftpPanel behind the lock screen", () => {
  it("takes no file drops", async () => {
    const host = await render();
    await setLocked(true);
    await drop(host, "locked.sh");
    expect(backend.uploads).toEqual([]);

    await setLocked(false);
    await drop(host, "unlocked.sh");
    expect(backend.uploads).toEqual(["unlocked.sh"]);
  });

  it("takes no native file drops in the app", async () => {
    backend.tauri = true;
    await render();
    await vi.waitFor(() => expect(backend.nativeDrop).not.toBeNull());
    await setLocked(true);
    await vi.waitFor(() => expect(backend.nativeDrop).toBeNull());

    await setLocked(false);
    await vi.waitFor(() => expect(backend.nativeDrop).not.toBeNull());
    const payload = { type: "drop" as const, paths: ["/tmp/unlocked.sh"], position: { x: 1, y: 1 } };
    await act(async () => backend.nativeDrop!({ payload }));
    expect(backend.uploads).toEqual(["/tmp/unlocked.sh"]);
  });

  it("loads the folder the lock refused after the unlock", async () => {
    await setLocked(true);
    const host = await render();
    expect(host.textContent).toContain(t("sftp.loadFailed"));

    await setLocked(false);
    expect(backend.homes).toBe(2);
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
  });

  it("opens the folder the lock refused after the unlock", async () => {
    const host = await render();
    await setLocked(true);
    const src = [...host.querySelectorAll("*")].find((el) => el.textContent === "src")!;
    await act(async () => void src.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })));
    expect(host.textContent).toContain(t("sftp.loadFailed"));

    await setLocked(false);
    expect(backend.lists.at(-1)).toBe("/home/me/src");
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
  });
});

async function renderPanel(initialActive = true) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const draw = (active: boolean) =>
    act(async () => root.render(<SftpPanel tabId="tab" sessionId="s1" hostId="h1" hostName="web" active={active} />));
  await draw(initialActive);
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return { host, setActive: draw };
}

function isSpinning(button: Element | null): boolean {
  const icon = button?.querySelector("i");
  return !!icon && [...icon.classList].some((name) => name.includes("spin"));
}

describe("SftpPanel automatic refresh", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    // A fresh jsdom document reports no focus, which stops polling unless an earlier test happened to focus an element.
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("polls modification time every 3 seconds and lists only when it changed", async () => {
    const host = await render();
    expect(backend.lists).toEqual([home]);

    backend.stats = [];
    await advance(3000);
    expect(backend.stats).toEqual([home]);
    expect(backend.lists).toEqual([home]);

    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    backend.list.mockResolvedValueOnce(folders("added", "src", "test"));
    await advance(3000);
    expect(backend.lists).toEqual([home, home]);
    expect(host.textContent).toContain("added");

    // One follow-up listing catches same-second changes, then normal mtime comparison resumes.
    await advance(3000);
    expect(backend.lists).toEqual([home, home, home]);

    await advance(3000);
    expect(backend.lists).toEqual([home, home, home]);
  });

  it("re-lists once on the next poll after a change to catch same-second updates", async () => {
    const host = await render();
    expect(backend.lists).toEqual([home]);

    // First change in second 2: poll sees mtime 2000 and lists "a".
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    backend.list.mockResolvedValueOnce(folders("a", "src", "test"));
    await advance(3000);
    expect(backend.lists).toEqual([home, home]);
    expect(host.textContent).toContain("a");

    // Second change in the same second: mtime stays 2000, but the next poll re-lists once and picks up "b".
    backend.list.mockResolvedValueOnce(folders("a", "b", "src", "test"));
    await advance(3000);
    expect(backend.lists).toEqual([home, home, home]);
    expect(host.textContent).toContain("b");

    // After the single follow-up listing, polling returns to normal mtime comparison.
    await advance(3000);
    expect(backend.lists).toEqual([home, home, home]);
  });

  it("stops polling when unfocused, inactive, or locked, and lists again on focus and tab activation", async () => {
    let focused = true;
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    const { setActive } = await renderPanel(true);
    expect(backend.lists).toEqual([home]);

    focused = false;
    await act(async () => void window.dispatchEvent(new Event("blur")));
    backend.stats = [];
    await advance(6000);
    expect(backend.stats).toEqual([]);
    expect(backend.lists).toEqual([home]);

    focused = true;
    await act(async () => void window.dispatchEvent(new Event("focus")));
    expect(backend.lists).toEqual([home, home]);

    await setActive(false);
    backend.stats = [];
    await advance(6000);
    expect(backend.stats).toEqual([]);
    expect(backend.lists).toEqual([home, home]);

    await setActive(true);
    expect(backend.lists).toEqual([home, home, home]);

    await setLocked(true);
    backend.stats = [];
    await advance(6000);
    expect(backend.stats).toEqual([]);
    expect(backend.lists).toEqual([home, home, home]);
  });

  it("keeps selection and scroll position on automatic refresh", async () => {
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const row = list.querySelector<HTMLElement>('[role="option"]')!;
    await act(async () => row.click());
    list.scrollTop = 100;

    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    backend.list.mockResolvedValueOnce(folders("a", "src", "test"));
    await advance(3000);

    expect(backend.lists).toEqual([home, home]);
    expect(list.querySelector('[aria-selected="true"]')?.textContent).toContain("src");
    expect(list.scrollTop).toBe(100);
  });

  it("keeps an open rename or new-folder field open and lists after it closes", async () => {
    let focused = true;
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    const host = await render();
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const row = list.querySelector<HTMLElement>('[role="option"]')!;

    await act(async () => row.click());
    await press(list, "F2");
    const renameInput = row.querySelector("input")!;
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    await advance(3000);
    expect(backend.lists).toEqual([home]);
    expect(document.activeElement).toBe(renameInput);

    await press(renameInput, "Escape");
    expect(backend.lists).toEqual([home, home]);

    const createBtn = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.newFolder")}"]`)!;
    await act(async () => createBtn.click());
    const createInput = list.querySelector("input")!;
    focused = false;
    await act(async () => void window.dispatchEvent(new Event("blur")));
    focused = true;
    await act(async () => void window.dispatchEvent(new Event("focus")));
    expect(backend.lists).toEqual([home, home]);
    expect(document.activeElement).toBe(createInput);

    await press(createInput, "Escape");
    expect(backend.lists).toEqual([home, home, home]);
  });

  it("leaves the list untouched on failed stat or automatic listing, with no spinner", async () => {
    const host = await render();
    const refreshBtn = host.querySelector(`button[aria-label="${t("sftp.refresh")}"]`);

    backend.stats = [];
    backend.stat.mockRejectedValueOnce(new Error("timeout"));
    await advance(3000);
    expect(backend.stats).toEqual([home]);
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
    expect(host.querySelectorAll('[role="option"]')).toHaveLength(2);

    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    backend.list.mockRejectedValueOnce(new Error("transient"));
    await advance(3000);
    expect(backend.lists).toEqual([home, home]);
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
    expect(host.querySelectorAll('[role="option"]')).toHaveLength(2);
    expect(isSpinning(refreshBtn)).toBe(false);

    // An empty folder shows no loading spinner during an automatic refresh.
    backend.list.mockResolvedValueOnce([]);
    await openFolder(host);
    const finish = holdListing();
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 3000 });
    await advance(3000);
    expect(backend.lists.at(-1)).toBe(src);
    expect(host.textContent).not.toContain(t("sftp.loading"));
    expect(isSpinning(refreshBtn)).toBe(false);
    await finish([]);
  });

  it("reads the baseline mtime from sftp_list without an extra sftp_stat call on open", async () => {
    const host = await render();
    expect(backend.stats).toEqual([]);
    expect(backend.lists).toEqual([home]);
    expect(host.querySelectorAll('[role="option"]')).toHaveLength(2);

    // No extra listing when the next poll reports the same mtime returned by sftp_list.
    await advance(3000);
    expect(backend.stats).toEqual([home]);
    expect(backend.lists).toEqual([home]);

    // A change after the baseline stat is picked up on the next poll.
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    backend.list.mockResolvedValueOnce(folders("added", "src", "test"));
    await advance(3000);
    expect(backend.lists).toEqual([home, home]);
    expect(host.textContent).toContain("added");
  });

  it("still lists when stat fails, ignores a stale listing after changing folders, and does not loop without mtime", async () => {
    backend.stat.mockRejectedValueOnce(new Error("unsupported"));
    const host = await render();
    expect(backend.stats).toEqual([]);
    expect(backend.lists).toEqual([home]);
    expect(host.querySelectorAll('[role="option"]')).toHaveLength(2);

    // Start opening src with a slow listing, then switch away before it resolves.
    backend.stat.mockResolvedValueOnce({ is_dir: true, size: 0, modified: 9999 });
    const finishSrc = holdListing();
    await openFolder(host);
    expect(backend.lists).toEqual([home, src]);

    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: null });
    const refreshBtn = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.refresh")}"]`)!;
    await act(async () => refreshBtn.click());
    expect(backend.lists).toEqual([home, src, home]);

    // Stale listing and stat from the aborted src open arrive late and must be ignored.
    await finishSrc([]);
    await advance(6000);
    expect(backend.lists).toEqual([home, src, home]);
  });

  it("does not run a deferred auto-refresh when closing an edit field while blurred, hidden, or inactive", async () => {
    let focused = true;
    let visibility: DocumentVisibilityState = "visible";
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
    const { host, setActive } = await renderPanel(true);
    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const row = list.querySelector<HTMLElement>('[role="option"]')!;

    // Deferred while blurred
    await act(async () => row.click());
    await press(list, "F2");
    const renameInput = row.querySelector("input")!;
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 2000 });
    await advance(3000);
    expect(backend.lists).toEqual([home]);

    focused = false;
    await act(async () => void window.dispatchEvent(new Event("blur")));
    await press(renameInput, "Escape");
    expect(backend.lists).toEqual([home]);

    focused = true;
    await act(async () => void window.dispatchEvent(new Event("focus")));
    expect(backend.lists).toEqual([home, home]);

    // Deferred while inactive tab
    const createBtn = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.newFolder")}"]`)!;
    await act(async () => createBtn.click());
    const createInput = list.querySelector("input")!;
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 3000 });
    await advance(3000);
    expect(backend.lists).toEqual([home, home]);

    await setActive(false);
    await press(createInput, "Escape");
    expect(backend.lists).toEqual([home, home]);

    await setActive(true);
    expect(backend.lists).toEqual([home, home, home]);

    // Deferred while document hidden
    await act(async () => createBtn.click());
    const hiddenInput = list.querySelector("input")!;
    backend.stat.mockResolvedValue({ is_dir: true, size: 0, modified: 4000 });
    await advance(3000);
    expect(backend.lists).toEqual([home, home, home]);

    visibility = "hidden";
    await act(async () => void document.dispatchEvent(new Event("visibilitychange")));
    await press(hiddenInput, "Escape");
    expect(backend.lists).toEqual([home, home, home]);
  });

  it("retries a background upload refresh after unlock when it failed with a locked error", async () => {
    await render();
    expect(backend.lists).toEqual([home]);

    // Backend locks before the frontend store reflects the lock state.
    backend.locked = true;
    uploadDone("one");
    await advance(100);
    expect(backend.lists).toEqual([home, home]);

    await setLocked(true);
    await setLocked(false);
    await advance(100);
    expect(backend.lists).toEqual([home, home, home]);
  });
});

describe("SftpPanel refresh feedback", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  it("spins the header refresh button for at least 500ms on header and menu refresh", async () => {
    const host = await render();
    const refreshBtn = host.querySelector<HTMLButtonElement>(`button[aria-label="${t("sftp.refresh")}"]`)!;
    expect(isSpinning(refreshBtn)).toBe(false);

    await act(async () => refreshBtn.click());
    expect(isSpinning(refreshBtn)).toBe(true);
    await advance(499);
    expect(isSpinning(refreshBtn)).toBe(true);
    await advance(1);
    expect(isSpinning(refreshBtn)).toBe(false);

    const list = host.querySelector<HTMLElement>('[role="listbox"]')!;
    const finish = holdListing();
    await act(async () => void list.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    const refreshItem = [...document.querySelectorAll('[role="menuitem"]')].find(
      (el) => el.textContent === t("sftp.menu.refresh"),
    ) as HTMLElement;
    await act(async () => refreshItem.click());
    expect(isSpinning(refreshBtn)).toBe(true);
    await advance(700);
    expect(isSpinning(refreshBtn)).toBe(true);
    await finish(folders("src", "test"));
    expect(isSpinning(refreshBtn)).toBe(false);
  });

  it("spins the retry button on the error message while retrying", async () => {
    const host = await render();
    backend.list.mockRejectedValueOnce(new Error("denied"));
    await openFolder(host);

    const retryBtn = () => [...host.querySelectorAll("button")].find((el) => el.textContent === t("btn.retry")) ?? null;
    expect(isSpinning(retryBtn())).toBe(false);

    let rejectRetry!: (e: Error) => void;
    backend.list.mockReturnValueOnce(
      new Promise<FileEntry[]>((_, reject) => {
        rejectRetry = reject;
      }),
    );
    await act(async () => retryBtn()!.click());
    expect(retryBtn()).not.toBeNull();
    expect(isSpinning(retryBtn())).toBe(true);

    await act(async () => rejectRetry(new Error("still denied")));
    expect(isSpinning(retryBtn())).toBe(true);
    await advance(499);
    expect(isSpinning(retryBtn())).toBe(true);
    await advance(1);
    expect(isSpinning(retryBtn())).toBe(false);

    await act(async () => retryBtn()!.click());
    expect(host.textContent).not.toContain(t("sftp.loadFailed"));
  });
});
