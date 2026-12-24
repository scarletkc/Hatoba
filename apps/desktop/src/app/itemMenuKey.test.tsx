import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
// jsdom has no scrollIntoView, which the keyboard selection calls too.
const scrollIntoView = vi.fn<(this: Element) => void>();
Element.prototype.scrollIntoView = scrollIntoView;

const { t } = await import("@/i18n");
const { ContextMenuHost } = await import("./ContextMenu");
const { useVaultData } = await import("./data");
const { useApp } = await import("./store");
const { ForwardsPage } = await import("@/features/hosts/ForwardsPage");
const { HostsPage } = await import("@/features/hosts/HostsPage");
const { useHostsUi } = await import("@/features/hosts/ui");
const { KeysPage } = await import("@/features/keys/KeysPage");
const { SftpPanel } = await import("@/features/sftp/SftpPanel");
const { SnippetsPage } = await import("@/features/snippets/SnippetsPage");
const { loadForwardRules } = await import("@/session/forwards");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const prefs = useApp.getState().prefs;
let unmount: (() => void) | null = null;

beforeEach(async () => {
  scrollIntoView.mockReset();
  useHostsUi.setState({ selection: [] });
  await act(() => useVaultData.getState().reload());
  await act(() => loadForwardRules());
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  useApp.setState({ prefs });
});

async function mount(page: ReactNode, patch: Partial<typeof prefs> = {}) {
  useApp.setState({ prefs: { ...prefs, host_probe: false, hosts_stats: false, ...patch } });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  act(() =>
    root.render(
      <>
        {page}
        <ContextMenuHost platform="windows" />
      </>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
  await vi.waitFor(async () => {
    await act(async () => {});
    expect(rows().length).toBeGreaterThan(2);
  });
}

const list = () => document.querySelector<HTMLElement>("[role=listbox]")!;
const rows = () => [...list().querySelectorAll<HTMLElement>("[role=option]")];
const selected = () => rows().filter((r) => r.getAttribute("aria-selected") === "true");
const menus = () => [...document.querySelectorAll<HTMLElement>("[role=menu]")];
const menuItems = () => menus().map((m) => [...m.querySelectorAll("button")].map((b) => b.textContent));

/** Whether the page left the event to the web view. */
function key(type: "keydown" | "keyup", init: KeyboardEventInit): boolean {
  let kept = true;
  act(() => {
    kept = document.activeElement!.dispatchEvent(new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init }));
  });
  return kept;
}

/** Opens the web view's own menu, unless the page keeps it from that. */
const native = vi.fn();
function contextMenu(target: Element, init: MouseEventInit = {}) {
  act(() => {
    if (target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, ...init }))) native();
  });
}

function rightClick(target: Element) {
  act(() => void target.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 2 })));
  contextMenu(target, { button: 2 });
}

const escape = () => key("keydown", { key: "Escape" });
const settle = () => act(() => new Promise((r) => setTimeout(r)));

/** What each web view does with the keys on the element that has the focus. */
const presses: Record<string, () => void> = {
  // Chromium sends the event with the key press, to the focused element, unless the page handled the press.
  "Shift+F10": () => {
    key("keydown", { key: "Shift", shiftKey: true });
    if (key("keydown", { key: "F10", shiftKey: true })) contextMenu(document.activeElement!, { shiftKey: true });
    key("keyup", { key: "F10", shiftKey: true });
    key("keyup", { key: "Shift" });
  },
  // On Windows it sends the Menu key's with the release, even if the page handled the press.
  "the Menu key on Windows": () => {
    key("keydown", { key: "ContextMenu" });
    key("keydown", { key: "ContextMenu", repeat: true });
    if (key("keyup", { key: "ContextMenu" })) contextMenu(document.activeElement!);
  },
  // WebKit picks the target under a point of the focused element, which can be any row.
  "the Menu key, hit-tested": () => {
    key("keydown", { key: "ContextMenu" });
    contextMenu(rows().at(-1)!, { button: 2 });
    key("keyup", { key: "ContextMenu" });
  },
  // macOS has no such event for these keys.
  "the Menu key on macOS": () => {
    key("keydown", { key: "ContextMenu" });
    key("keyup", { key: "ContextMenu" });
  },
};

const lists: Record<string, () => Promise<void>> = {
  "the hosts list": () => mount(<HostsPage group={null} />, { hosts_view: "list" }),
  "the host cards": () => mount(<HostsPage group={null} />, { hosts_view: "cards" }),
  "the resource table": () => mount(<HostsPage group={null} />, { hosts_view: "list", hosts_stats: true }),
  "the forwards list": () => mount(<ForwardsPage hostId={null} />),
  "the SFTP file list": () => mount(<SftpPanel tabId="tab" sessionId="s1" hostId="h1" hostName="web" active />),
  "the keys list": () => mount(<KeysPage />),
  "the snippets list": () => mount(<SnippetsPage />),
};
/** They show the selected item beside the list, so one always is. */
const alwaysSelects = ["the keys list"];
const multiple = ["the hosts list", "the host cards", "the resource table", "the SFTP file list"];

describe.each(Object.keys(lists))("%s", (name) => {
  beforeEach(async () => {
    native.mockReset();
    await lists[name]();
    act(() => list().focus());
  });

  it.each(Object.keys(presses))("opens the selected item's menu, and no other, with %s", async (press) => {
    key("keydown", { key: "ArrowDown" });
    const [row] = selected();
    rightClick(row);
    const [expected] = menuItems();
    expect(expected.length).toBeGreaterThan(1);
    escape();
    expect(menus()).toEqual([]);

    // Out of view until the list scrolls it in.
    const inView = new Set<Element>();
    scrollIntoView.mockImplementation(function (this: Element) {
      inView.add(this);
    });
    row.getBoundingClientRect = () => new DOMRect(40, inView.has(row) ? 300 : 9000, 600, 44);
    presses[press]();
    await settle();
    expect(menuItems()).toEqual([expected]);
    expect(native).not.toHaveBeenCalled();
    expect(selected().map((r) => r.dataset.id)).toEqual([row.dataset.id]);
    expect(menus()[0].style.left).toBe("40px");
    expect(menus()[0].style.top).toBe("344px");
    expect(document.activeElement).toBe(menus()[0]);
    escape();
    expect(menus()).toEqual([]);
    expect(document.activeElement).toBe(list());
  });

  it.skipIf(alwaysSelects.includes(name)).each(Object.keys(presses))(
    "opens nothing with nothing selected and %s",
    async (press) => {
      expect(selected()).toEqual([]);
      presses[press]();
      await settle();
      expect(menus()).toEqual([]);
      expect(native).not.toHaveBeenCalled();
      expect(document.activeElement).toBe(list());
    },
  );

  it.runIf(multiple.includes(name))("opens the menu of several selected items", async () => {
    key("keydown", { key: "ArrowDown" });
    rightClick(selected()[0]);
    const [ofOne] = menuItems();
    escape();
    key("keydown", { key: "ArrowDown", shiftKey: true });
    const picked = selected();
    expect(picked).toHaveLength(2);
    rightClick(picked[0]);
    const [expected] = menuItems();
    expect(expected).not.toEqual(ofOne);
    escape();
    presses["Shift+F10"]();
    await settle();
    expect(menuItems()).toEqual([expected]);
    expect(selected()).toEqual(picked);
  });
});

describe("the context menu keys", () => {
  beforeEach(() => native.mockReset());

  it("leave a right-click its own menu right after", async () => {
    await lists["the SFTP file list"]();
    act(() => list().focus());
    // The key's release goes to another window.
    key("keydown", { key: "ContextMenu" });
    rightClick(list());
    expect(menuItems()).toEqual([expect.arrayContaining([t("sftp.menu.refresh")])]);
  });

  it("open no second menu when a row is clicked before the key is released", async () => {
    await lists["the SFTP file list"]();
    act(() => list().focus());
    key("keydown", { key: "ArrowDown" });
    key("keydown", { key: "ContextMenu" });
    escape();
    const [row] = selected();
    act(
      () => void row.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerType: "mouse" })),
    );
    if (key("keyup", { key: "ContextMenu" })) contextMenu(document.activeElement!);
    expect(menus()).toEqual([]);
    expect(native).not.toHaveBeenCalled();
    expect(selected()).toHaveLength(1);
  });

  it("open the search field's menu after a list's", async () => {
    await lists["the hosts list"]();
    act(() => list().focus());
    key("keydown", { key: "ArrowDown" });
    presses["the Menu key on Windows"]();
    await settle();
    escape();
    act(() => document.querySelector("input")!.focus());
    presses["the Menu key on Windows"]();
    expect(menuItems()).toEqual([expect.arrayContaining([`${t("edit.paste")}Ctrl+V`])]);
  });

  it("open the text field's menu while a file is renamed, and leave the name open", async () => {
    await lists["the SFTP file list"]();
    act(() => list().focus());
    key("keydown", { key: "ArrowDown" });
    key("keydown", { key: "F2" });
    const field = document.activeElement as HTMLInputElement;
    expect(field.tagName).toBe("INPUT");
    // In development Shift lets the web view's own menu through.
    vi.stubEnv("DEV", false);
    for (const press of ["the Menu key on Windows", "Shift+F10"]) {
      presses[press]();
      expect(menuItems()).toEqual([
        [`${t("edit.cut")}Ctrl+X`, expect.anything(), expect.anything(), expect.anything()],
      ]);
      expect(native).not.toHaveBeenCalled();
      escape();
      expect(document.activeElement).toBe(field);
    }
    vi.unstubAllEnvs();
  });

  it("open the search field's menu, not the selected host's", async () => {
    await lists["the hosts list"]();
    act(() => list().focus());
    key("keydown", { key: "ArrowDown" });
    act(() => document.querySelector("input")!.focus());
    presses["the Menu key on Windows"]();
    expect(menuItems()).toEqual([expect.arrayContaining([`${t("edit.paste")}Ctrl+V`])]);
  });
});
