import { act, Fragment, StrictMode, useEffect, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ComboField,
  confirm,
  ConfirmHost,
  Dialog,
  focusOwner,
  FormDialog,
  Menu,
  Modal,
  overlayStyles,
  setOverlaysLocked,
  useMenu,
  type MenuEntry,
} from "./overlay";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  setOverlaysLocked(false);
});

function render(ui: React.ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

describe("Modal", () => {
  it("focuses the first control in the tab order", () => {
    render(
      <Modal>
        <button type="button" disabled>
          Disabled
        </button>
        <button type="button">First</button>
        <button type="button">Second</button>
      </Modal>,
    );
    expect(document.activeElement?.textContent).toBe("First");
  });

  it("honors autoFocus on a control inside Modal instead of falling back to the first button", () => {
    render(
      <Modal>
        <button type="button">Discard</button>
        <button type="button" autoFocus>
          Upload
        </button>
      </Modal>,
    );
    expect(document.activeElement?.textContent).toBe("Upload");
  });

  it("starts on the default of a dialog that takes another's place", () => {
    let swap = () => {};
    function Page() {
      const [second, setSecond] = useState(false);
      swap = () => setSecond(true);
      return (
        <Modal key={second ? "second" : "first"}>
          <button type="button">Discard</button>
          <button type="button" autoFocus>
            {second ? "Second" : "First"}
          </button>
        </Modal>
      );
    }
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    render(<Page />);
    act(() => swap());
    expect(document.activeElement?.textContent).toBe("Second");
    opener.remove();
  });

  it("honors autoFocus in development mode too, where its effects run twice", () => {
    const moved: Node[] = [];
    const observer = new MutationObserver((records) => {
      for (const r of records) moved.push(...r.removedNodes);
    });
    observer.observe(document.body, { childList: true });
    render(
      <StrictMode>
        <Modal>
          <button type="button">Discard</button>
          <button type="button" autoFocus>
            Upload
          </button>
        </Modal>
      </StrictMode>,
    );
    observer.takeRecords().forEach((r) => moved.push(...r.removedNodes));
    observer.disconnect();
    expect(moved).toEqual([]);
    expect(document.activeElement?.textContent).toBe("Upload");
  });

  it.each([
    ["", Fragment],
    [" in development mode", StrictMode],
  ])("honors autoFocus when the lock screen, which appears with it, takes the focus%s", (_, Mode) => {
    function LockScreen() {
      const field = useRef<HTMLInputElement>(null);
      useEffect(() => field.current?.focus(), []);
      return <input ref={field} />;
    }
    let lock = () => {};
    function App() {
      const [locked, setLocked] = useState(false);
      lock = () => setLocked(true);
      return (
        <>
          {locked && <LockScreen />}
          {locked && (
            <Modal whileLocked>
              <button type="button">Discard</button>
              <button type="button" autoFocus>
                Cancel
              </button>
            </Modal>
          )}
        </>
      );
    }
    render(
      <Mode>
        <App />
      </Mode>,
    );
    act(lock);
    expect(document.activeElement?.textContent).toBe("Cancel");
  });

  /** The page opens a lower modal, which opens an upper one. */
  function openTwo() {
    let set: (open: { lower: boolean; upper: boolean }) => void = () => {};
    function App() {
      const [open, setOpen] = useState({ lower: false, upper: false });
      set = (next) => act(() => setOpen(next));
      return (
        <>
          <button type="button" id="page">
            Page
          </button>
          {open.lower && (
            <Modal>
              <button type="button">Lower</button>
            </Modal>
          )}
          {open.upper && (
            <Modal>
              <button type="button">Upper</button>
            </Modal>
          )}
        </>
      );
    }
    render(<App />);
    // Without a focus, the active element is the body, whose text is the page's.
    const focused = () => document.activeElement?.closest("button")?.textContent;
    document.getElementById("page")!.focus();
    set({ lower: true, upper: false });
    set({ lower: true, upper: true });
    expect(focused()).toBe("Upper");
    return { set, focused };
  }

  it("leaves the focus with a dialog above it, which then gives it back to the page", () => {
    const { set, focused } = openTwo();
    set({ lower: false, upper: true });
    expect(focused()).toBe("Upper");
    set({ lower: false, upper: false });
    expect(focused()).toBe("Page");
  });

  it("gives the focus back to the page as it closes together with a dialog above it", () => {
    const { set, focused } = openTwo();
    set({ lower: false, upper: false });
    expect(focused()).toBe("Page");
  });

  it("gives the focus back to the page through a dialog above it, also when it closes as the app locks", () => {
    const { set, focused } = openTwo();
    act(() => setOverlaysLocked(true));
    set({ lower: false, upper: true });
    act(() => setOverlaysLocked(false));
    set({ lower: false, upper: false });
    expect(focused()).toBe("Page");
  });

  it("keeps the focus from the page while it is open, also after the lock screen hid it", () => {
    const { set, focused } = openTwo();
    act(() => setOverlaysLocked(true));
    act(() => setOverlaysLocked(false));
    set({ lower: true, upper: false });
    expect(focused()).not.toBe("Page");
  });

  it("closes only the top dialog on Escape after an unlock, where its listener comes first in the page's order", () => {
    let show: (names: string[]) => void = () => {};
    function App() {
      const [open, setOpen] = useState<string[]>([]);
      // For a real key press the browser lets React update before it calls the next listener.
      show = (names) => flushSync(() => setOpen(names));
      return ["Upper", "Lower"].map(
        (name) =>
          open.includes(name) && (
            <Modal key={name} onClose={() => show(open.filter((x) => x !== name))}>
              <button type="button">{name}</button>
            </Modal>
          ),
      );
    }
    render(<App />);
    act(() => show(["Lower"]));
    act(() => show(["Lower", "Upper"]));
    act(() => setOverlaysLocked(true));
    act(() => setOverlaysLocked(false));
    const escape = () => {
      act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true })));
      return [...document.querySelectorAll("button")].map((b) => b.textContent);
    };
    expect(escape()).toEqual(["Lower"]);
    expect(escape()).toEqual([]);
  });

  it("goes around at its ends when Tab leaves it, and to its start when the focus comes from behind it", () => {
    render(
      <>
        <button type="button">Behind</button>
        <Modal>
          <button type="button">First</button>
          <button type="button">Middle</button>
          <button type="button">Last</button>
          <button type="button" disabled>
            Disabled
          </button>
        </Modal>
      </>,
    );
    const focused = () => document.activeElement?.textContent;
    const button = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!;
    const [start, end] = document.querySelectorAll<HTMLElement>(`.${overlayStyles.focusGuard}`);
    // The browser gives Tab to the neighbouring guard; jsdom has no tab order of its own.
    act(() => start.focus());
    expect(focused()).toBe("Last");
    act(() => end.focus());
    expect(focused()).toBe("First");
    act(() => button("Behind").focus());
    act(() => start.focus());
    expect(focused()).toBe("First");
  });

  it("holds the focus itself while all its controls are disabled", () => {
    render(
      <Modal>
        <button type="button" disabled>
          Upgrade
        </button>
      </Modal>,
    );
    const backdrop = document.querySelector(`.${overlayStyles.backdrop}`);
    const guards = document.querySelectorAll<HTMLElement>(`.${overlayStyles.focusGuard}`);
    for (const guard of guards) {
      act(() => guard.focus());
      expect(document.activeElement).toBe(backdrop);
    }
  });

  it("no longer counts as an open dialog while its copy fades out", async () => {
    const fading = { effect: { getComputedTiming: () => ({ endTime: 140 }) }, finished: new Promise(() => {}) };
    Object.defineProperty(HTMLElement.prototype, "getAnimations", { value: () => [fading], configurable: true });
    try {
      const dialog = <Dialog title="Delete host" actions={<button type="button">Delete</button>} />;
      function Page({ open }: { open: boolean }) {
        return open ? dialog : null;
      }
      const host = document.createElement("div");
      document.body.appendChild(host);
      const root = createRoot(host);
      unmount = () => {
        root.unmount();
        host.remove();
      };
      act(() => root.render(<Page open />));
      expect(document.querySelector("[aria-modal]")).not.toBeNull();
      await act(async () => root.render(<Page open={false} />));
      expect(document.querySelector("[data-closing]")?.textContent).toContain("Delete host");
      expect(document.querySelector("[aria-modal], [role='alertdialog']")).toBeNull();
    } finally {
      delete (HTMLElement.prototype as { getAnimations?: unknown }).getAnimations;
      // Removes the copy, whose animation never ends here.
      act(() => setOverlaysLocked(true));
    }
  });

  it("skips the unselected tabs of a tablist", () => {
    render(
      <Modal>
        <div role="tablist">
          <button type="button" role="tab" tabIndex={-1}>
            General
          </button>
          <button type="button" role="tab" tabIndex={0} aria-selected>
            About
          </button>
        </div>
        <button type="button">Close</button>
      </Modal>,
    );
    expect(document.activeElement?.textContent).toBe("About");
  });
});

describe("Dialog", () => {
  it("is named by its title", () => {
    render(<Dialog title="Delete 2 items?" actions={null} />);
    const id = document.querySelector("[role='alertdialog']")!.getAttribute("aria-labelledby")!;
    expect(document.getElementById(id)?.textContent).toBe("Delete 2 items?");
  });

  it("offers a line break only between CJK words, and keeps the text whole", () => {
    const title = "永久删除所选项目？";
    const body = "这些项目及所选文件夹中的所有内容会从服务器上永久删除，无法撤销。";
    render(<Dialog title={title} body={body} actions={null} />);
    const text = [...document.body.querySelectorAll(`.${overlayStyles.dialogText}`)];
    expect(text.map((el) => el.textContent)).toEqual([title, body]);
    for (const el of text) expect(el.querySelector("wbr")).not.toBeNull();
    expect(text[1].innerHTML.split("<wbr>").some((run) => run.includes("无法"))).toBe(true);
  });

  it("leaves English and a body of elements as they are", () => {
    render(<Dialog title="Delete 2 items?" body={<p>这个文件夹会从服务器上永久删除。</p>} actions={null} />);
    expect(document.body.querySelector("wbr")).toBeNull();
    const text = [...document.body.querySelectorAll(`.${overlayStyles.dialogText}`)];
    expect(text.map((el) => el.textContent)).toEqual(["Delete 2 items?"]);
  });
});

describe("FormDialog", () => {
  const show = (props: { busy?: boolean; disabled?: boolean }) => {
    const onSubmit = vi.fn();
    const onClose = vi.fn();
    render(
      <FormDialog title="Rename" submitLabel="Save" onSubmit={onSubmit} onClose={onClose} {...props}>
        <input aria-label="Name" />
      </FormDialog>,
    );
    const [cancel, save] = document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button');
    const escape = () =>
      act(() => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      });
    return { onSubmit, onClose, cancel: cancel!, save: save!, escape };
  };

  it("submits its form from its action, which is outside the form", () => {
    const { onSubmit, onClose, save } = show({});
    act(() => save.click());
    expect(onSubmit).toHaveBeenCalledOnce();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("submits nothing until it is filled in, and can still be closed", () => {
    const { onSubmit, onClose, cancel, save } = show({ disabled: true });
    act(() => save.click());
    expect(onSubmit).not.toHaveBeenCalled();
    act(() => cancel.click());
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("stays open while it is busy", () => {
    const { onSubmit, onClose, cancel, save, escape } = show({ busy: true });
    act(() => {
      cancel.click();
      save.click();
    });
    escape();
    expect(onClose).not.toHaveBeenCalled();
    expect(onSubmit).not.toHaveBeenCalled();
  });
});

describe("Menu", () => {
  beforeEach(() => {
    // jsdom has no scrollIntoView, which the arrow keys call.
    Element.prototype.scrollIntoView = vi.fn();
  });
  afterEach(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });

  const key = (k: string) => act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: k })));
  const click = (el: Element | null | undefined) => act(() => (el as HTMLElement).click());
  const radios = () => [...document.querySelectorAll("[role=group] [role=menuitemradio]")];
  const checked = () => radios().map((b) => b.getAttribute("aria-checked"));

  /** Shows a menu after what opens it has taken the focus, as a click or a key does in the app. */
  function Later({ children }: { children: ReactNode }) {
    const [shown, setShown] = useState(false);
    useEffect(() => setShown(true), []);
    return shown && children;
  }

  function Picker({ onClose, onSelect }: { onClose: () => void; onSelect: () => void }) {
    const [level, setLevel] = useState("default");
    return (
      <Menu
        anchor={{ x: 0, y: 0 }}
        onClose={onClose}
        entries={[
          { label: "Model", checked: true, onSelect },
          {
            kind: "choice",
            label: "Thinking Level",
            options: ["default", "low", "high"].map((value) => ({ value, label: value.toUpperCase() })),
            value: level,
            onChange: setLevel,
          },
          { label: "Keep", checked: false, keepOpen: true, onSelect },
        ]}
      />
    );
  }

  it("shows a logo in place of an icon", () => {
    const logo = <svg data-logo="" />;
    render(
      <Menu anchor={{ x: 0, y: 0 }} onClose={() => {}} entries={[{ label: "Vendor", icon: logo, onSelect() {} }]} />,
    );
    const item = document.querySelector("[role=menuitem]");
    expect(item?.querySelector("[aria-hidden=true] > [data-logo]")).not.toBeNull();
    expect(item?.textContent).toBe("Vendor");
  });

  it("picks an option of a choice row without closing", () => {
    const onClose = vi.fn();
    const onSelect = vi.fn();
    render(<Picker onClose={onClose} onSelect={onSelect} />);
    expect(document.querySelector("[role=group]")?.getAttribute("aria-label")).toBe("Thinking Level");
    expect(checked()).toEqual(["true", "false", "false"]);
    click(radios()[2]);
    expect(checked()).toEqual(["false", "false", "true"]);
    expect(onClose).not.toHaveBeenCalled();

    key("ArrowDown");
    key("ArrowDown");
    key("ArrowLeft");
    expect(checked()).toEqual(["false", "true", "false"]);
    key("ArrowLeft");
    key("ArrowLeft");
    expect(checked()).toEqual(["true", "false", "false"]);
    key("Enter");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("closes on Escape without closing the sheet around it", () => {
    const onClose = vi.fn();
    const onSheetClose = vi.fn();
    render(
      <Modal onClose={onSheetClose}>
        <button type="button">Field</button>
        <Later>
          <Picker onClose={onClose} onSelect={() => {}} />
        </Later>
      </Modal>,
    );
    key("Escape");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSheetClose).not.toHaveBeenCalled();
    expect(document.activeElement?.textContent).toBe("Field");
  });

  it("stays open for a keep-open item", () => {
    const onClose = vi.fn();
    const onSelect = vi.fn();
    render(<Picker onClose={onClose} onSelect={onSelect} />);
    const keep = document.querySelectorAll("[role=menuitemcheckbox]");
    expect(keep).toHaveLength(1);
    click(keep[0]);
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    click(document.querySelector("[role=menu] > [role=menuitemradio]"));
    expect(onSelect).toHaveBeenCalledTimes(2);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  describe("submenus", () => {
    const menus = () => [...document.querySelectorAll("[role=menu]")];
    const row = (label: string) =>
      [...document.querySelectorAll<HTMLElement>("[role=menuitem]")].find((b) => b.textContent === label);
    const active = () => document.getElementById(menus()[0]?.getAttribute("aria-activedescendant") ?? "")?.textContent;

    function Bar({ onClose, onSelect }: { onClose: () => void; onSelect: (label: string) => void }) {
      return (
        <Menu
          anchor={{ x: 0, y: 0 }}
          onClose={onClose}
          entries={[
            {
              kind: "submenu",
              label: "File",
              entries: [
                { label: "Settings", onSelect: () => onSelect("Settings") },
                { kind: "separator" },
                { label: "Exit", onSelect: () => onSelect("Exit") },
              ],
            },
            {
              kind: "submenu",
              label: "Edit",
              entries: [
                { label: "Undo", disabled: true, onSelect: () => onSelect("Undo") },
                { label: "Copy", onSelect: () => onSelect("Copy") },
              ],
            },
            { label: "About", onSelect: () => onSelect("About") },
          ]}
        />
      );
    }

    it("opens with → or Enter, starts on its first enabled row, and goes back with ← and Escape", () => {
      const onClose = vi.fn();
      const onSelect = vi.fn();
      render(<Bar onClose={onClose} onSelect={onSelect} />);
      key("ArrowDown");
      key("ArrowDown");
      expect(active()).toBe("Edit");
      key("ArrowRight");
      expect(menus()).toHaveLength(2);
      expect(row("Edit")?.getAttribute("aria-expanded")).toBe("true");
      expect(active()).toBe("Copy");
      key("ArrowLeft");
      expect(menus()).toHaveLength(1);
      expect(active()).toBe("Edit");
      key("Enter");
      expect(active()).toBe("Copy");
      key("Escape");
      expect(menus()).toHaveLength(1);
      expect(onClose).not.toHaveBeenCalled();
      key("Escape");
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(onSelect).not.toHaveBeenCalled();
    });

    it("runs a row of the submenu with Enter or a click, and closes the whole menu", () => {
      const onClose = vi.fn();
      const onSelect = vi.fn();
      render(<Bar onClose={onClose} onSelect={onSelect} />);
      key("ArrowDown");
      key("ArrowRight");
      key("ArrowDown");
      key("Enter");
      expect(onSelect).toHaveBeenLastCalledWith("Exit");
      expect(onClose).toHaveBeenCalledTimes(1);

      click(row("Edit"));
      click(row("Copy"));
      expect(onSelect).toHaveBeenLastCalledWith("Copy");
      expect(onClose).toHaveBeenCalledTimes(2);
    });

    it("keeps the menu open on a press in the submenu", () => {
      const onClose = vi.fn();
      render(<Bar onClose={onClose} onSelect={() => {}} />);
      click(row("File"));
      act(() => void menus()[1]!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
      expect(onClose).not.toHaveBeenCalled();
      act(() => void document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
      expect(onClose).toHaveBeenCalledTimes(1);
    });

    /** The pointer moving from one row to another at (x, y), as a browser reports it. */
    const move = (from: Element | undefined, to: Element | undefined, x = 0, y = 0) =>
      act(() => {
        const at = { bubbles: true, clientX: x, clientY: y };
        if (from) from.dispatchEvent(new MouseEvent("mouseout", { ...at, relatedTarget: to ?? null }));
        else to!.dispatchEvent(new MouseEvent("mouseover", at));
      });
    const expanded = () => document.querySelector("[aria-expanded=true]")?.textContent;

    it("opens and swaps submenus at once under the pointer", () => {
      render(<Bar onClose={() => {}} onSelect={() => {}} />);
      move(undefined, row("File"));
      expect(expanded()).toBe("File");
      move(row("File"), row("Edit"));
      expect(expanded()).toBe("Edit");
      expect(active()).toBe("Edit");
      move(row("Edit"), row("About"));
      expect(menus()).toHaveLength(1);
    });

    it("closes a submenu the pointer opened with ←, and owns its rows", () => {
      render(<Bar onClose={() => {}} onSelect={() => {}} />);
      move(undefined, row("File"));
      const sub = menus()[1]!;
      expect(menus()[0]!.getAttribute("aria-owns")).toBe(sub.id);
      expect(row("File")!.getAttribute("aria-controls")).toBe(sub.id);
      key("ArrowLeft");
      expect(menus()).toHaveLength(1);
      expect(active()).toBe("File");
      expect(menus()[0]!.hasAttribute("aria-owns")).toBe(false);
    });

    it("keeps the submenu while the pointer heads into it, and shows what it stops on", () => {
      vi.useFakeTimers();
      try {
        render(<Bar onClose={() => {}} onSelect={() => {}} />);
        move(undefined, row("File"));
        // Beside the menu, whose rows end at x = 200.
        menus()[1]!.getBoundingClientRect = () => new DOMRect(200, 0, 180, 100);
        move(row("File"), row("Edit"), 160, 30);
        act(
          () =>
            void row("Edit")!.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 165, clientY: 32 })),
        );
        expect(expanded()).toBe("File");
        expect(active()).toBe("File");
        act(() => void vi.advanceTimersByTime(300));
        expect(expanded()).toBe("Edit");

        // Moving down instead leaves the way into the submenu, and the row under it shows at once.
        move(row("Edit"), row("About"), 150, 40);
        act(
          () =>
            void row("About")!.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 150, clientY: 60 })),
        );
        expect(menus()).toHaveLength(1);
        expect(active()).toBe("About");
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it("goes to the last item on ↑ from nothing highlighted", () => {
    const onSelect = vi.fn();
    render(
      <Menu
        anchor={{ x: 0, y: 0 }}
        onClose={() => {}}
        entries={[
          { label: "System", onSelect: () => onSelect("System") },
          { kind: "separator" },
          { label: "English", onSelect: () => onSelect("English") },
          { label: "日本語", onSelect: () => onSelect("日本語") },
        ]}
      />,
    );
    key("ArrowUp");
    key("Enter");
    expect(onSelect).toHaveBeenCalledWith("日本語");
  });

  it("passes over disabled items with the arrow keys", () => {
    const onSelect = vi.fn();
    render(
      <Menu
        anchor={{ x: 0, y: 0 }}
        onClose={() => {}}
        entries={[
          { label: "Copy", disabled: true, onSelect: () => onSelect("Copy") },
          { label: "Paste", onSelect: () => onSelect("Paste") },
          { kind: "separator" },
          { label: "Select All", disabled: true, onSelect: () => onSelect("Select All") },
        ]}
      />,
    );
    key("ArrowUp");
    key("Enter");
    expect(onSelect).toHaveBeenCalledWith("Paste");
  });

  it("drops the highlight when the pointer leaves the item", () => {
    const onSelect = vi.fn();
    render(<Menu anchor={{ x: 0, y: 0 }} onClose={() => {}} entries={[{ label: "Item", onSelect }]} />);
    const item = document.querySelector("[role=menuitem]")!;
    const pointer = (type: string) =>
      act(() => void item.dispatchEvent(new MouseEvent(type, { bubbles: true, relatedTarget: document.body })));
    pointer("mouseover");
    pointer("mouseout");
    key("Enter");
    expect(onSelect).not.toHaveBeenCalled();
    pointer("mouseover");
    key("Enter");
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  /** The menu's layout size, which placement reads (jsdom lays nothing out). */
  const menuSize = (width: number, height: number) => {
    const w = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(width);
    const h = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(height);
    return {
      mockRestore: () => {
        w.mockRestore();
        h.mockRestore();
      },
    };
  };

  it("opens above its button, not over it, when it doesn't fit below", () => {
    const rect = menuSize(200, 120);
    try {
      render(
        <Menu
          anchor={{ x: 0, y: window.innerHeight - 20, above: 600 }}
          onClose={() => {}}
          entries={[{ label: "Item", onSelect: () => {} }]}
        />,
      );
      expect((document.querySelector("[role=menu]") as HTMLElement).style.top).toBe("480px");
    } finally {
      rect.mockRestore();
    }
  });

  it("scrolls on the side of its button with more room when it fits on neither", () => {
    const rect = menuSize(200, 700);
    const place = () => {
      const { top, maxHeight } = (document.querySelector("[role=menu]") as HTMLElement).style;
      return { top, maxHeight };
    };
    const open = (anchor: { y: number; above: number }) => {
      render(
        <Menu anchor={{ x: 0, ...anchor }} onClose={() => {}} entries={[{ label: "Item", onSelect: () => {} }]} />,
      );
    };
    try {
      expect(window.innerHeight).toBe(768);
      open({ y: 428, above: 392 });
      expect(place()).toEqual({ top: "8px", maxHeight: "384px" });
      act(() => unmount?.());
      open({ y: 228, above: 192 });
      expect(place()).toEqual({ top: "228px", maxHeight: "532px" });
    } finally {
      rect.mockRestore();
    }
  });

  it("stays inside the painted window surface, not its transparent margin, while floating", () => {
    const rect = menuSize(200, 120);
    const root = document.documentElement;
    const anchor = { x: window.innerWidth - 10, y: window.innerHeight - 140 };
    const pos = () => {
      const { left, top } = (document.querySelector("[role=menu]") as HTMLElement).style;
      return { left, top };
    };
    try {
      render(<Menu anchor={anchor} onClose={() => {}} entries={[{ label: "Item", onSelect: () => {} }]} />);
      expect(pos()).toEqual({ left: `${window.innerWidth - 208}px`, top: `${window.innerHeight - 140}px` });
      act(() => unmount?.());

      root.dataset.floating = "";
      root.style.setProperty("--win-pad-px", "22");
      render(<Menu anchor={anchor} onClose={() => {}} entries={[{ label: "Item", onSelect: () => {} }]} />);
      // 8px inside the surface's right edge, and flipped up since the bottom would land in the margin.
      expect(pos()).toEqual({ left: `${window.innerWidth - 230}px`, top: `${window.innerHeight - 268}px` });
    } finally {
      rect.mockRestore();
      delete root.dataset.floating;
      root.style.removeProperty("--win-pad-px");
    }
  });

  it("closes when its button is pressed again", () => {
    function Trigger() {
      const menu = useMenu();
      return (
        <>
          <button type="button" id="trigger" onClick={(e) => menu.openBelow(e.currentTarget)}>
            Open
          </button>
          {menu.anchor && (
            <Menu anchor={menu.anchor} onClose={menu.close} entries={[{ label: "Item", onSelect: () => {} }]} />
          )}
        </>
      );
    }
    render(<Trigger />);
    const trigger = document.getElementById("trigger")!;
    const press = () =>
      act(() => {
        trigger.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
        trigger.click();
      });
    press();
    expect(document.querySelector("[role=menu]")).not.toBeNull();
    press();
    expect(document.querySelector("[role=menu]")).toBeNull();
    press();
    expect(document.querySelector("[role=menu]")).not.toBeNull();
    act(() => void document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
    expect(document.querySelector("[role=menu]")).toBeNull();
  });

  it("keeps every key from the focused list behind it", () => {
    const onClose = vi.fn();
    const onSelect = vi.fn();
    const behind: string[] = [];
    render(
      <>
        <div id="list" tabIndex={0} onKeyDown={(e) => behind.push(e.key)} />
        <Menu anchor={{ x: 0, y: 0 }} onClose={onClose} entries={[{ label: "Edit", onSelect }]} />
      </>,
    );
    const list = document.getElementById("list")!;
    const press = (k: string) => {
      const e = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true });
      act(() => void list.dispatchEvent(e));
      return e;
    };
    press("Enter");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSelect).not.toHaveBeenCalled();
    press("ArrowDown");
    press("ArrowRight");
    press("Enter");
    expect(onSelect).toHaveBeenCalledTimes(1);
    // Typing doesn't reach a text field or the shell either.
    expect(press("a").defaultPrevented).toBe(true);
    press("Delete");
    press("Tab");
    expect(behind).toEqual([]);
  });

  const menu = () => document.querySelector<HTMLElement>("[role=menu]");
  const active = () => document.getElementById(menu()?.getAttribute("aria-activedescendant") ?? "");

  it("takes the focus and names the highlighted item, or a choice's option, for a screen reader", () => {
    render(
      <>
        <input id="field" autoFocus />
        <Later>
          <Picker onClose={() => {}} onSelect={() => {}} />
        </Later>
      </>,
    );
    expect(document.activeElement).toBe(menu());
    expect(active()).toBeNull();
    key("ArrowDown");
    expect(active()?.textContent).toBe("Model");
    expect(active()?.scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    key("ArrowDown");
    expect(active()?.getAttribute("role")).toBe("menuitemradio");
    expect(active()?.textContent).toBe("DEFAULT");
    key("ArrowRight");
    expect(active()?.textContent).toBe("LOW");
    // The pointer moves the same highlight.
    act(
      () =>
        void document
          .querySelector("[role=menuitemcheckbox]")!
          .dispatchEvent(new MouseEvent("mouseover", { bubbles: true })),
    );
    expect(active()?.textContent).toBe("Keep");
    key("Escape");
    expect(document.activeElement?.id).toBe("field");
  });

  it("gives the focus back without telling what opened it", () => {
    const told: string[] = [];
    const onClose = vi.fn();
    render(
      <>
        <input
          id="field"
          autoFocus
          onFocus={() => told.push("focus")}
          onBlur={() => told.push("blur")}
          ref={(el) => el?.addEventListener("blur", () => told.push("native blur"))}
        />
        <Later>
          <Menu anchor={{ x: 0, y: 0 }} onClose={onClose} entries={[{ label: "Edit", onSelect: () => {} }]} />
        </Later>
      </>,
    );
    told.length = 0;
    expect(document.activeElement).toBe(menu());
    // A press on an item leaves the focus on the menu.
    const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    act(() => void menu()!.querySelector("[role=menuitem]")!.dispatchEvent(press));
    expect(press.defaultPrevented).toBe(true);
    // A press elsewhere gives the focus back first, for the press to move it on from there.
    act(() => void document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(document.activeElement?.id).toBe("field");
    expect(told).toEqual([]);
  });

  it("tells what opened it when something else takes the focus", () => {
    const told: string[] = [];
    const onClose = vi.fn();
    render(
      <>
        <input id="field" autoFocus onBlur={() => told.push("blur")} />
        <button type="button" id="other">
          Settings
        </button>
        <Later>
          <Menu anchor={{ x: 0, y: 0 }} onClose={onClose} entries={[{ label: "Edit", onSelect: () => {} }]} />
        </Later>
      </>,
    );
    expect(document.activeElement).toBe(menu());
    act(() => document.getElementById("other")!.focus());
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(told).toEqual(["blur"]);
  });

  function Opener({ entries }: { entries: (open: (what: string) => void) => MenuEntry[] }) {
    const menu = useMenu();
    const [opened, setOpened] = useState<string | null>(null);
    return (
      <>
        <button type="button" id="opener" onClick={(e) => menu.openBelow(e.currentTarget)}>
          More
        </button>
        {menu.anchor && <Menu anchor={menu.anchor} onClose={menu.close} entries={entries(setOpened)} />}
        {opened === "dialog" && (
          <Modal onClose={() => setOpened(null)}>
            <input id="name" />
          </Modal>
        )}
        {opened === "find" && <Find />}
      </>
    );
  }

  function Find() {
    const ref = useRef<HTMLInputElement>(null);
    useEffect(() => ref.current?.focus(), []);
    return <input ref={ref} id="find" />;
  }

  const open = () =>
    act(() => {
      // A click focuses the button, as it does in the app.
      document.getElementById("opener")!.focus();
      document.getElementById("opener")!.click();
    });

  it("gives the focus back before an item runs, so a dialog it opens returns it there", () => {
    render(<Opener entries={(open) => [{ label: "Rename", onSelect: () => open("dialog") }]} />);
    open();
    expect(document.activeElement).toBe(menu());
    click(menu()!.querySelector("[role=menuitem]"));
    expect(document.activeElement?.id).toBe("name");
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(document.activeElement?.id).toBe("opener");
  });

  it("leaves the focus where an item puts it", () => {
    render(<Opener entries={(open) => [{ label: "Find", onSelect: () => open("find") }]} />);
    open();
    key("ArrowDown");
    key("Enter");
    expect(menu()).toBeNull();
    expect(document.activeElement?.id).toBe("find");
  });

  it("gives the focus back when its button closes it", () => {
    render(<Opener entries={() => [{ label: "Edit", onSelect: () => {} }]} />);
    open();
    expect(document.activeElement).toBe(menu());
    // Closed by its owner: the button toggles it, and on macOS a press doesn't focus the button.
    click(document.getElementById("opener"));
    expect(menu()).toBeNull();
    expect(document.activeElement?.id).toBe("opener");
  });

  it("tells what opened it when it can't take the focus back", () => {
    render(<Opener entries={() => [{ label: "Edit", onSelect: () => {} }]} />);
    open();
    const told: string[] = [];
    const opener = document.getElementById("opener") as HTMLButtonElement;
    opener.addEventListener("blur", () => told.push("blur"));
    // As in a tab that was hidden.
    opener.disabled = true;
    key("Escape");
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(document.body);
    expect(told).toEqual(["blur"]);
  });

  it("leaves the focus to the lock screen when the app locks, and tells what opened it", () => {
    render(<Opener entries={() => [{ label: "Edit", onSelect: () => {} }]} />);
    open();
    const told: string[] = [];
    document.getElementById("opener")!.addEventListener("blur", () => told.push("blur"));
    act(() => setOverlaysLocked(true));
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(document.body);
    expect(told).toEqual(["blur"]);
  });

  it("lets a dialog opened over it by a shortcut give the focus back to what opened it", () => {
    function App() {
      const [settings, setSettings] = useState(false);
      useEffect(() => {
        const onKey = (e: KeyboardEvent) => e.key === "," && setSettings(true);
        window.addEventListener("keydown", onKey, true);
        return () => window.removeEventListener("keydown", onKey, true);
      }, []);
      return (
        <>
          <Opener entries={() => [{ label: "Edit", onSelect: () => {} }]} />
          {settings && (
            <Modal onClose={() => setSettings(false)}>
              <input id="name" />
            </Modal>
          )}
        </>
      );
    }
    render(<App />);
    open();
    expect(focusOwner(document.activeElement)?.id).toBe("opener");
    key(",");
    expect(menu()).toBeNull();
    expect(document.activeElement?.id).toBe("name");
    key("Escape");
    expect(document.activeElement?.id).toBe("opener");
  });

  it("keeps text that comes without a key press from the field behind it", () => {
    render(
      <>
        <input id="field" autoFocus />
        <Later>
          <Menu anchor={{ x: 0, y: 0 }} onClose={() => {}} entries={[{ label: "Edit", onSelect: () => {} }]} />
        </Later>
      </>,
    );
    const text = new InputEvent("beforeinput", { inputType: "insertText", data: "x", bubbles: true, cancelable: true });
    act(() => void menu()!.dispatchEvent(text));
    expect(text.defaultPrevented).toBe(true);
  });

  it("tells what opened it when the app goes to the background", () => {
    const told: string[] = [];
    const onClose = vi.fn();
    render(
      <>
        <input id="field" autoFocus onBlur={() => told.push("blur")} />
        <Later>
          <Menu anchor={{ x: 0, y: 0 }} onClose={onClose} entries={[{ label: "Edit", onSelect: () => {} }]} />
        </Later>
      </>,
    );
    act(() => void window.dispatchEvent(new FocusEvent("blur")));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(told).toEqual(["blur"]);
    // The browser tells it that it has the focus again when the app comes back.
    expect(document.activeElement?.id).toBe("field");
  });
});

describe("app lock", () => {
  it("hides an open modal while locked and shows it again after unlocking", () => {
    render(
      <Modal>
        <textarea defaultValue="SECRET-KEY-MARKER" />
      </Modal>,
    );
    expect(document.body.textContent).toContain("SECRET-KEY-MARKER");
    act(() => setOverlaysLocked(true));
    expect(document.body.textContent).not.toContain("SECRET-KEY-MARKER");
    act(() => setOverlaysLocked(false));
    expect(document.body.querySelector("textarea")?.value).toBe("SECRET-KEY-MARKER");
  });

  it("shows a modal opened on the lock screen", () => {
    act(() => setOverlaysLocked(true));
    const onClose = vi.fn();
    render(
      <Modal whileLocked onClose={onClose}>
        <input defaultValue="Recovery code" />
      </Modal>,
    );
    expect(document.body.querySelector("input")?.value).toBe("Recovery code");
    expect(document.activeElement?.tagName).toBe("INPUT");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("cancels a pending confirmation when the app locks", async () => {
    render(<ConfirmHost />);
    let answer: Promise<boolean> | undefined;
    act(() => {
      answer = confirm({ title: "Paste 2 lines?", confirmLabel: "Paste" });
    });
    expect(document.body.textContent).toContain("Paste 2 lines?");
    act(() => setOverlaysLocked(true));
    await expect(answer).resolves.toBe(false);
    expect(document.body.textContent).not.toContain("Paste 2 lines?");
  });

  it("refuses new confirmations while locked", async () => {
    render(<ConfirmHost />);
    act(() => setOverlaysLocked(true));
    let answer: Promise<boolean> | undefined;
    act(() => {
      answer = confirm({ title: "Delete?", confirmLabel: "Delete" });
    });
    await expect(answer).resolves.toBe(false);
    expect(document.body.textContent).not.toContain("Delete?");
  });
});

describe("stacked modals, confirm displacement, and menu listeners", () => {
  it("closes only the topmost modal on Escape, and blocks Escape beneath a non-closable top modal", () => {
    const closeBottom = vi.fn();
    const closeTop = vi.fn();
    function Stack({ topOpen, topClosable }: { topOpen: boolean; topClosable: boolean }) {
      return (
        <>
          <Modal onClose={closeBottom}>
            <button type="button">Bottom</button>
          </Modal>
          {topOpen && (
            <Modal onClose={topClosable ? closeTop : undefined}>
              <button type="button">Top</button>
            </Modal>
          )}
        </>
      );
    }

    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    unmount = () => {
      root.unmount();
      host.remove();
    };

    act(() => root.render(<Stack topOpen topClosable={false} />));
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(closeBottom).not.toHaveBeenCalled();

    act(() => root.render(<Stack topOpen topClosable />));
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(closeTop).toHaveBeenCalledTimes(1);
    expect(closeBottom).not.toHaveBeenCalled();

    act(() => root.render(<Stack topOpen={false} topClosable />));
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(closeBottom).toHaveBeenCalledTimes(1);
  });

  it("keeps nested modal Escape order and DOM stacking across app lock and unlock", () => {
    const closeOuter = vi.fn();
    const closeInner = vi.fn();
    render(
      <Modal onClose={closeOuter}>
        <button type="button">Outer</button>
        <Modal onClose={closeInner}>
          <button type="button">Inner</button>
        </Modal>
      </Modal>,
    );

    const backdrops = () => [...document.body.querySelectorAll(`.${overlayStyles.backdrop}`)];
    expect(backdrops().map((el) => el.textContent)).toEqual(["Outer", "Inner"]);

    act(() => setOverlaysLocked(true));
    expect(backdrops()).toHaveLength(0);
    expect(document.body.textContent).not.toContain("Outer");
    expect(document.body.textContent).not.toContain("Inner");

    act(() => setOverlaysLocked(false));
    expect(backdrops().map((el) => el.textContent)).toEqual(["Outer", "Inner"]);

    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(closeInner).toHaveBeenCalledTimes(1);
    expect(closeOuter).not.toHaveBeenCalled();
  });

  it("resolves a displaced pending confirm with false when a second confirm opens", async () => {
    render(<ConfirmHost />);
    let first!: Promise<boolean>;
    let second!: Promise<boolean>;
    act(() => {
      first = confirm({ title: "First?", confirmLabel: "OK" });
      second = confirm({ title: "Second?", confirmLabel: "OK" });
    });
    await expect(first).resolves.toBe(false);
    expect(document.body.textContent).toContain("Second?");
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    await expect(second).resolves.toBe(false);
  });

  it("fills a ComboField from its menu, reads the options when it opens, and says when there are none", async () => {
    Element.prototype.scrollIntoView = vi.fn();
    const onChange = vi.fn();
    let ports: string[] = [];
    function Field() {
      const [options, setOptions] = useState<string[]>([]);
      return (
        <ComboField
          value="COM3"
          onChange={onChange}
          listLabel="Choose Port"
          emptyLabel="No ports"
          options={options.map((value) => ({ value, label: value }))}
          onOpen={async () => setOptions(ports)}
        />
      );
    }
    const items = () => [...document.querySelectorAll<HTMLButtonElement>("[role=menu] button")];
    const press = () =>
      act(async () => document.querySelector<HTMLButtonElement>('[aria-label="Choose Port"]')!.click());
    try {
      render(<Field />);
      await press();
      expect(items().map((b) => b.textContent)).toEqual(["No ports"]);
      expect(items()[0].disabled).toBe(true);
      act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
      expect(document.activeElement).toBe(document.querySelector("input"));

      ports = ["COM3", "COM5"];
      await act(async () => {
        document
          .querySelector("input")!
          .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
      });
      expect(items().map((b) => b.textContent)).toEqual(["COM3", "COM5"]);
      act(() => items()[1].click());
      expect(onChange).toHaveBeenCalledExactlyOnceWith("COM5");
    } finally {
      delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    }
  });

  it("keeps Menu window listeners registered across highlight re-renders", () => {
    const addSpy = vi.spyOn(window, "addEventListener");
    Element.prototype.scrollIntoView = vi.fn();
    try {
      render(
        <Menu
          anchor={{ x: 0, y: 0 }}
          onClose={() => {}}
          entries={[
            { label: "One", onSelect: () => {} },
            { label: "Two", onSelect: () => {} },
          ]}
        />,
      );
      const before = addSpy.mock.calls.filter(([type]) => type === "keydown").length;
      expect(before).toBe(1);
      act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown" })));
      act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown" })));
      const after = addSpy.mock.calls.filter(([type]) => type === "keydown").length;
      expect(after).toBe(before);
    } finally {
      addSpy.mockRestore();
      delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    }
  });
});
