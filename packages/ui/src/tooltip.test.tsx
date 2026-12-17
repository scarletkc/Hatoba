import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IconButton } from "./controls";
import { setOverlaysLocked } from "./overlay";
import { Tooltip, TOOLTIP_DELAY, TOOLTIP_SKIP } from "./tooltip";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
let rerender: (ui: ReactNode) => void = () => {};
// The tooltips share when the last one went, so each test starts well after the one before.
let clock = 0;

beforeEach(() => {
  clock += 60_000;
  vi.useFakeTimers();
  vi.setSystemTime(clock);
});

afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  setOverlaysLocked(false);
  vi.useRealTimers();
});

function render(ui: ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(ui));
  rerender = (next) => act(() => root.render(next));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

const button = (name: string) => document.querySelector<HTMLButtonElement>(`[data-name="${name}"]`)!;
const tooltip = () => document.querySelector('[role="tooltip"]');

/** React makes pointerenter and pointerleave out of the pointerover and pointerout the browser sends. */
function pointer(type: string, target: Element, pointerType = "mouse", from: Element = document.body) {
  const out = type === "pointerover" || type === "pointerout";
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, relatedTarget: out ? from : null });
  Object.defineProperty(e, "pointerType", { value: pointerType });
  act(() => {
    target.dispatchEvent(e);
  });
}

const enter = (target: Element, pointerType?: string, from?: Element) =>
  pointer("pointerover", target, pointerType, from);
const leave = (target: Element, to?: Element) => pointer("pointerout", target, "mouse", to);
const wait = (ms: number) =>
  act(() => {
    vi.advanceTimersByTime(ms);
  });

function Lock({ onPointerEnter }: { onPointerEnter?: () => void }) {
  return (
    <Tooltip label="Lock" shortcut="Ctrl+Shift+L">
      <button type="button" data-name="lock" onPointerEnter={onPointerEnter}>
        L
      </button>
    </Tooltip>
  );
}

describe("Tooltip", () => {
  it("shows the label and the shortcut once the pointer has rested on the control", () => {
    render(<Lock />);
    enter(button("lock"));
    wait(TOOLTIP_DELAY - 1);
    expect(tooltip()).toBeNull();
    wait(1);
    expect(tooltip()?.textContent).toBe("LockCtrl+Shift+L");
    expect(tooltip()?.querySelector("kbd")?.textContent).toBe("Ctrl+Shift+L");
  });

  it("names a control without a name of its own, and describes one with a name, with the shortcut", () => {
    render(
      <>
        <Lock />
        <Tooltip label="Stop and send the queued message" shortcut="Esc">
          <button type="button" data-name="stop" aria-label="Stop">
            S
          </button>
        </Tooltip>
      </>,
    );
    expect(button("lock").getAttribute("aria-label")).toBe("Lock (Ctrl+Shift+L)");
    expect(button("lock").hasAttribute("aria-description")).toBe(false);
    expect(button("stop").getAttribute("aria-label")).toBe("Stop");
    expect(button("stop").getAttribute("aria-description")).toBe("Stop and send the queued message (Esc)");
    // An empty title keeps a titled row around it from showing a native tooltip too.
    expect(button("lock").getAttribute("title")).toBe("");

    rerender(
      <>
        <Tooltip label="Send" shortcut="Enter">
          <button type="button" data-name="send" aria-label="Send">
            S
          </button>
        </Tooltip>
        <Tooltip label="12% used">
          <button type="button" data-name="meter" aria-label="Context: 12% used">
            M
          </button>
        </Tooltip>
      </>,
    );
    expect(button("send").getAttribute("aria-description")).toBe("Enter");
    expect(button("meter").hasAttribute("aria-description")).toBe(false);
  });

  it("shows nothing for the pointer leaving before the delay, or for touch and focus", () => {
    render(<Lock />);
    enter(button("lock"));
    wait(TOOLTIP_DELAY / 2);
    leave(button("lock"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();

    enter(button("lock"), "touch");
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();

    act(() => button("lock").focus());
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();
  });

  it("goes when the pointer leaves", () => {
    render(<Lock />);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    leave(button("lock"));
    expect(tooltip()).toBeNull();
  });

  it("goes on a press and stays away until the pointer comes back", () => {
    render(<Lock />);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    pointer("pointerdown", button("lock"));
    expect(tooltip()).toBeNull();
    wait(TOOLTIP_DELAY * 2);
    expect(tooltip()).toBeNull();

    leave(button("lock"));
    wait(TOOLTIP_SKIP);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).not.toBeNull();
  });

  it("goes on a key, which still reaches the app", () => {
    const onKey = vi.fn();
    window.addEventListener("keydown", onKey);
    render(<Lock />);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    act(() => {
      button("lock").dispatchEvent(escape);
    });
    window.removeEventListener("keydown", onKey);
    expect(tooltip()).toBeNull();
    expect(onKey).toHaveBeenCalledOnce();
    expect(escape.defaultPrevented).toBe(false);
  });

  it("goes when the pointer arrives anywhere else, as over a control that turned disabled", () => {
    render(
      <>
        <Lock />
        <p data-name="text">text</p>
      </>,
    );
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    pointer("pointerover", document.querySelector('[data-name="text"]')!);
    expect(tooltip()).toBeNull();
  });

  it("shows the next one at once while the pointer runs along a row, then waits again", () => {
    render(
      <>
        <IconButton icon="arrow-left" label="Back" data-name="back" />
        <IconButton icon="arrow-right" label="Forward" data-name="forward" />
      </>,
    );
    enter(button("back"));
    wait(TOOLTIP_DELAY);
    leave(button("back"));
    wait(TOOLTIP_SKIP - 1);
    enter(button("forward"));
    expect(tooltip()?.textContent).toBe("Forward");

    leave(button("forward"));
    wait(TOOLTIP_SKIP);
    enter(button("back"));
    expect(tooltip()).toBeNull();
    wait(TOOLTIP_DELAY);
    expect(tooltip()?.textContent).toBe("Back");
  });

  it("goes and waits while disabled, as on the sidebar toggle while the sidebar peeks out", () => {
    const toggle = (disabled: boolean) => (
      <Tooltip label="Show Sidebar" shortcut="Ctrl+Shift+S" disabled={disabled}>
        <button type="button" data-name="toggle">
          S
        </button>
      </Tooltip>
    );
    render(toggle(false));
    enter(button("toggle"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).not.toBeNull();
    rerender(toggle(true));
    expect(tooltip()).toBeNull();

    leave(button("toggle"));
    enter(button("toggle"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();
  });

  it("shows nothing over the menu its control has open", () => {
    const menu = (open: boolean) => (
      <Tooltip label="Add">
        <button type="button" data-name="add" aria-haspopup="menu" aria-expanded={open}>
          +
        </button>
      </Tooltip>
    );
    render(menu(true));
    enter(button("add"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();
    leave(button("add"));
    rerender(menu(false));
    enter(button("add"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()?.textContent).toBe("Add");
  });

  it("shows the one of a control inside another, and the outer one again beside it", () => {
    render(
      <Tooltip label="Sync">
        <button type="button" data-name="sync">
          <span>Sync</span>
          <Tooltip label="Working">
            <span data-name="activity" role="img" />
          </Tooltip>
        </button>
      </Tooltip>,
    );
    const shown = () => [...document.querySelectorAll('[role="tooltip"]')].map((el) => el.textContent);
    enter(button("sync"));
    wait(TOOLTIP_DELAY);
    expect(shown()).toEqual(["Sync"]);

    leave(button("sync"), button("activity"));
    enter(button("activity"), "mouse", button("sync"));
    expect(shown()).toEqual(["Working"]);
    wait(TOOLTIP_DELAY);
    expect(shown()).toEqual(["Working"]);

    leave(button("activity"), button("sync"));
    enter(button("sync"), "mouse", button("activity"));
    expect(shown()).toEqual(["Sync"]);
  });

  it("takes away the copy still fading out when the app locks", async () => {
    const fading = { effect: { getComputedTiming: () => ({ endTime: 140 }) }, finished: new Promise(() => {}) };
    const getAnimations = vi.fn(() => [fading]);
    Object.defineProperty(HTMLElement.prototype, "getAnimations", { value: getAnimations, configurable: true });
    try {
      render(<Lock />);
      enter(button("lock"));
      wait(TOOLTIP_DELAY);
      leave(button("lock"));
      await act(async () => {});
      expect(document.querySelector("[data-closing]")?.textContent).toBe("LockCtrl+Shift+L");
      act(() => setOverlaysLocked(true));
      expect(document.querySelector("[data-closing]")).toBeNull();
    } finally {
      delete (HTMLElement.prototype as { getAnimations?: unknown }).getAnimations;
    }
  });

  it("keeps the control's own pointer handlers", () => {
    const onPointerEnter = vi.fn();
    render(<Lock onPointerEnter={onPointerEnter} />);
    enter(button("lock"));
    expect(onPointerEnter).toHaveBeenCalledOnce();
  });

  it("shows nothing over the lock screen, but for a control on it", () => {
    act(() => setOverlaysLocked(true));
    render(
      <>
        <Lock />
        <Tooltip label="Show" whileLocked>
          <button type="button" data-name="reveal">
            R
          </button>
        </Tooltip>
      </>,
    );
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()).toBeNull();
    leave(button("lock"));
    wait(TOOLTIP_SKIP);
    enter(button("reveal"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()?.textContent).toBe("Show");
  });

  it("sits under the control, and over it where the window ends", () => {
    render(<Lock />);
    const place = (top: number) =>
      vi.spyOn(button("lock"), "getBoundingClientRect").mockReturnValue(new DOMRect(100, top, 28, 28));
    place(10);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    expect(parseFloat((tooltip() as HTMLElement).style.top)).toBeGreaterThan(10 + 28);
    leave(button("lock"));
    wait(TOOLTIP_SKIP);

    place(window.innerHeight - 30);
    enter(button("lock"));
    wait(TOOLTIP_DELAY);
    expect(parseFloat((tooltip() as HTMLElement).style.top)).toBeLessThan(window.innerHeight - 30);
  });
});

describe("IconButton", () => {
  it("shows a hint in place of its label, which still names it", () => {
    render(<IconButton icon="arrow-counter-clockwise" label="Revert" hint="Wait for the turn" data-name="revert" />);
    expect(button("revert").getAttribute("aria-label")).toBe("Revert");
    enter(button("revert"));
    wait(TOOLTIP_DELAY);
    expect(tooltip()?.textContent).toBe("Wait for the turn");
  });
});
