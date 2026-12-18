import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LiveSession } from "@/session/session";

vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
// jsdom has no scrollIntoView, which the active row calls.
Element.prototype.scrollIntoView = vi.fn();

const { t } = await import("@/i18n");
const { useVaultData } = await import("@/app/data");
const { SuggestionList } = await import("./Suggestions");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const HISTORY = ["df -h", "git status", "ls -la"];

const session = {
  tabId: "t1",
  focus: vi.fn(),
  acceptListed: vi.fn(async () => {}),
  removeListed: vi.fn(),
  listContext: () => ({ typed: "", cursor: null }),
  subscribeHistory: () => () => {},
  commandHistory: () => HISTORY,
};
const onSave = vi.fn();
const onClose = vi.fn();
let unmount: () => void;

beforeEach(() => {
  vi.clearAllMocks();
  useVaultData.setState({
    snippets: [
      { id: "a", name: "Disk", command: "df -h", tags: ["storage"] },
      { id: "b", name: "Deploy", command: "cd /srv\ngit pull", tags: [] },
    ],
  });
  const host = document.body.appendChild(document.createElement("div"));
  const button = host.appendChild(document.createElement("button"));
  const root = createRoot(host.appendChild(document.createElement("div")));
  act(() =>
    root.render(
      <SuggestionList session={session as unknown as LiveSession} button={button} onSave={onSave} onClose={onClose} />,
    ),
  );
  unmount = () => {
    act(() => root.unmount());
    host.remove();
  };
});

afterEach(() => {
  unmount();
  useVaultData.setState({ snippets: [] });
});

const input = () => document.querySelector<HTMLInputElement>("[role=combobox]")!;
const options = () => [...document.querySelectorAll<HTMLElement>("[role=option]")];
const press = (key: string, init: KeyboardEventInit = {}) =>
  act(
    () => void input().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init })),
  );
const type = (text: string) =>
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input(), text);
    input().dispatchEvent(new Event("input", { bubbles: true }));
  });

describe("SuggestionList", () => {
  it("lists the snippets, then the history without the commands that are snippets", () => {
    expect(options().map((o) => o.textContent)).toEqual([
      "Diskdf -h",
      "Deploycd /srv ⏎ git pull",
      "git status",
      "ls -la",
    ]);
  });

  it("selects the command that the search begins before a snippet found by its tag", () => {
    useVaultData.setState({ snippets: [{ id: "c", name: "Release", command: "./ship.sh", tags: ["git"] }] });
    type("git");
    expect(options().map((o) => [o.textContent, o.getAttribute("aria-selected")])).toEqual([
      ["Release./ship.sh", "false"],
      ["git status", "true"],
    ]);
    type("rel");
    press("Enter");
    expect(session.acceptListed).toHaveBeenCalledWith("./ship.sh");
  });

  it("scrolls to the selected row when it opens and when the search changes", () => {
    const scrolledTo = () => vi.mocked(Element.prototype.scrollIntoView).mock.contexts.at(-1);
    expect(scrolledTo()).toBe(options()[0]);
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    type("d");
    expect(scrolledTo()).toBe(options()[0]);
  });

  it("fills in a snippet's command with Enter", () => {
    press("ArrowDown");
    press("Enter");
    expect(session.acceptListed).toHaveBeenCalledWith("cd /srv\ngit pull");
    expect(onClose).toHaveBeenCalled();
  });

  it("removes a command from the history with Shift+Delete, and leaves a snippet alone", () => {
    press("Delete", { shiftKey: true });
    expect(session.removeListed).not.toHaveBeenCalled();
    press("ArrowUp");
    press("Delete", { shiftKey: true });
    expect(session.removeListed).toHaveBeenCalledWith("ls -la");
  });

  it("offers to save a command of the history, not to fill it in", () => {
    const save = () => options().flatMap((o) => [...o.querySelectorAll("button")]);
    expect(save()).toEqual([]);
    press("ArrowUp");
    expect(save().map((b) => b.getAttribute("aria-label"))).toEqual([`${t("terminal.suggest.save")} (Ctrl+S)`]);
    act(() => save()[0].click());
    expect(onSave).toHaveBeenCalledWith("ls -la");
    expect(session.acceptListed).not.toHaveBeenCalled();
  });

  it("saves a command of the history with Ctrl+S, and leaves a snippet alone", () => {
    press("s", { ctrlKey: true });
    expect(onSave).not.toHaveBeenCalled();
    press("ArrowUp");
    press("s", { ctrlKey: true });
    expect(onSave).toHaveBeenCalledWith("ls -la");
  });
});
