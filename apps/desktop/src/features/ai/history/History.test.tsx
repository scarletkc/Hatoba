import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView } from "@/ipc/types";

const ipc = vi.hoisted(() => ({
  list: vi.fn<() => Promise<AiConversationView[]>>(),
  rename: vi.fn<(id: string, title: string) => Promise<AiConversationView>>(),
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { ai_conversations_list: ipc.list, ai_conversation_rename: ipc.rename },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { t } = await import("@/i18n");
const { resetForLock } = await import("../actions/slots");
const { History } = await import("./History");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const conv = (id: string, title: string): AiConversationView => ({
  id,
  title,
  host_id: null,
  quick_target: null,
  origin: null,
  local: null,
  pinned: false,
  context_start: null,
  effort: null,
  created_at: 0,
  updated_at: 0,
  last_activity: 0,
});

let unmount: (() => void) | null = null;

beforeEach(() => {
  useApp.setState({ phase: "unlocked" });
  ipc.list.mockReset().mockResolvedValue([conv("a", "Deploy notes"), conv("b", "Disk usage")]);
  ipc.rename.mockReset().mockImplementation(async (id, title) => conv(id, title));
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

/** `panelKeys` hears the keys that reach the AI panel around the history. */
async function render(panelKeys?: () => void) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <div onKeyDown={panelKeys}>
        <History slotId="home" currentId={null} onClose={() => {}} />
      </div>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

const rows = (host: HTMLElement) => [...host.querySelectorAll<HTMLElement>('[role="listitem"]')];
const more = (row: HTMLElement) =>
  row.querySelector<HTMLButtonElement>(`button[aria-label="${t("ai.history.more")}"]`)!;
const field = (row: HTMLElement) => row.querySelector("input")!;

async function chooseRename() {
  const item = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (el) => el.textContent === t("btn.rename"),
  )!;
  await act(async () => item.click());
}

async function type(input: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function press(target: Element, key: string) {
  await act(async () => void target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));
}

/** A keydown that repeats while the key is held. Returns whether something took it. */
async function hold(target: Element, key: string) {
  const e = new KeyboardEvent("keydown", { key, repeat: true, bubbles: true, cancelable: true });
  await act(async () => void target.dispatchEvent(e));
  return e.defaultPrevented;
}

describe("History behind the lock screen", () => {
  it("reads the list again after the unlock", async () => {
    const host = await render();
    expect(rows(host)).toHaveLength(2);
    await act(async () => {
      resetForLock();
      useApp.setState({ phase: "locked" });
    });
    expect(rows(host)).toHaveLength(0);
    expect(ipc.list).toHaveBeenCalledTimes(1);
    await act(async () => useApp.setState({ phase: "unlocked" }));
    expect(rows(host)).toHaveLength(2);
  });
});

describe("History rename", () => {
  it("gives the focus to the row's More button when Enter or Escape ends it", async () => {
    const host = await render();
    const [first, second] = rows(host);

    // From the row's More button, which a click focuses.
    await act(async () => {
      more(second).focus();
      more(second).click();
    });
    await chooseRename();
    expect(document.activeElement).toBe(field(second));
    await type(field(second), "Disk usage on web");
    await press(field(second), "Enter");
    expect(document.activeElement).toBe(more(second));
    expect(ipc.rename).toHaveBeenCalledExactlyOnceWith("b", "Disk usage on web");

    // From the row's context menu, with nothing focused before.
    act(() => (document.activeElement as HTMLElement).blur());
    await act(async () => void first.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    await chooseRename();
    await type(field(first), "Deploy");
    await press(field(first), "Escape");
    expect(field(first)).toBeNull();
    expect(document.activeElement).toBe(more(first));
    expect(ipc.rename).toHaveBeenCalledOnce();
  });

  it("leaves the focus where it went when the focus leaves the field", async () => {
    const host = await render();
    const [first] = rows(host);
    await act(async () => void first.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    await chooseRename();
    await type(field(first), "Deploy");
    const search = host.querySelector<HTMLInputElement>(`input[placeholder="${t("ai.search")}"]`)!;
    await act(async () => search.focus());
    expect(field(first)).toBeNull();
    expect(document.activeElement).toBe(search);
    expect(ipc.rename).toHaveBeenCalledExactlyOnceWith("a", "Deploy");
  });

  it("acts once on a held Enter or Escape that closed the field", async () => {
    // The AI panel stops a running reply on an Escape that reaches it.
    const panelKeys = vi.fn();
    const host = await render(panelKeys);
    const [first] = rows(host);
    await act(async () => void first.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));
    await chooseRename();
    await press(field(first), "Escape");
    expect(document.activeElement).toBe(more(first));
    // Taken, which also keeps the button from opening its menu again.
    expect(await hold(more(first), "Escape")).toBe(true);
    expect(await hold(more(first), "Enter")).toBe(true);
    expect(panelKeys).not.toHaveBeenCalled();
    await press(more(first), "Escape");
    expect(panelKeys).toHaveBeenCalledOnce();
  });
});
