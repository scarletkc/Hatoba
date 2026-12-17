import { describe, expect, it, vi } from "vitest";
import type { AppMenuEntry } from "@/ipc/types";

// Only the builder is under test, not the hook that reads the app's state.
vi.mock("./store", () => ({ useApp: Object.assign(() => null, { getState: () => ({}) }) }));
vi.mock("./sidebarLayout", () => ({ useSidebarShown: () => true }));
vi.mock("./tabs", () => ({ useTabs: () => false }));
vi.mock("./history", () => ({ useHistory: () => false, canGoBack: () => false, canGoForward: () => false }));

import { keyAction, menuBar, type MenuBarState } from "./menuBar";

const UNLOCKED: MenuBarState = {
  unlocked: true,
  onHome: false,
  back: true,
  forward: false,
  update: null,
  installing: false,
  sidebarShown: true,
  aiOpen: false,
};

type Action = Extract<AppMenuEntry, { kind: "action" }>;
const actions = (st: MenuBarState): Action[] =>
  menuBar("en", st)
    .submenus.flatMap((sub) => sub.entries)
    .filter((e): e is Action => e.kind === "action");

describe("menuBar", () => {
  it("keeps macOS's own menus and the items that reach the page's fields", () => {
    const bar = menuBar("en", UNLOCKED);
    expect(bar.submenus.map((sub) => [sub.title, sub.role])).toEqual([
      ["Hatoba", null],
      ["File", null],
      ["Edit", null],
      ["View", null],
      ["Go", null],
      ["Window", "window"],
      ["Help", "help"],
    ]);
    const standard = (title: string) =>
      bar.submenus.find((sub) => sub.title === title)!.entries.flatMap((e) => (e.kind === "standard" ? [e.item] : []));
    expect(standard("Edit")).toEqual(["undo", "redo", "cut", "copy", "paste", "select_all"]);
    expect(standard("Hatoba")).toEqual(["services", "hide", "hide_others", "show_all", "quit"]);
  });

  it("names the toggles by what they do now", () => {
    const labels = (st: MenuBarState) => actions(st).map((e) => e.label);
    expect(labels(UNLOCKED)).toEqual(expect.arrayContaining(["Hide Sidebar", "Show AI Panel"]));
    expect(labels({ ...UNLOCKED, sidebarShown: false, aiOpen: true })).toEqual(
      expect.arrayContaining(["Show Sidebar", "Hide AI Panel"]),
    );
  });

  it("offers the release a check found in place of the check", () => {
    expect(actions(UNLOCKED).map((e) => e.action)).toContain("check_updates");
    const found = actions({ ...UNLOCKED, update: "0.9.0" });
    expect(found.map((e) => e.action)).not.toContain("check_updates");
    expect(found.find((e) => e.action === "update")).toMatchObject({ label: "Update to v0.9.0", enabled: true });
    expect(
      actions({ ...UNLOCKED, update: "0.9.0", installing: true }).find((e) => e.action === "update")?.enabled,
    ).toBe(false);
  });

  it("leaves only Close Window and Report a Problem on while locked", () => {
    const on = actions({ ...UNLOCKED, unlocked: false }).filter((e) => e.enabled);
    expect(on.map((e) => e.action)).toEqual(["close_window", "report"]);
  });

  it("turns off what has nothing to act on", () => {
    const enabled = (st: MenuBarState) =>
      Object.fromEntries(actions(st).map((e) => [e.action, e.enabled])) as Record<string, boolean>;
    expect(enabled(UNLOCKED)).toMatchObject({ close_tab: true, back: true, forward: false });
    expect(enabled({ ...UNLOCKED, onHome: true, back: false, forward: true })).toMatchObject({
      close_tab: false,
      back: false,
      forward: true,
    });
  });

  it("knows which item a key of Hatoba's stands for", () => {
    const key = (init: KeyboardEventInit) => keyAction(new KeyboardEvent("keydown", init));
    expect(key({ key: "l", code: "KeyL", metaKey: true })).toBe("lock");
    expect(key({ key: "s", code: "KeyS", metaKey: true, ctrlKey: true })).toBe("sidebar");
    expect(key({ key: "=", code: "Equal", metaKey: true })).toBe("zoom_in");
    expect(key({ key: "Tab", code: "Tab", ctrlKey: true, shiftKey: true })).toBe("prev_tab");
    expect(key({ key: "c", code: "KeyC", metaKey: true })).toBeNull();
  });

  it("follows the interface's language", () => {
    const bar = menuBar("zh-CN", UNLOCKED);
    expect(bar.submenus.map((sub) => sub.title)).toEqual(["Hatoba", "文件", "编辑", "显示", "前往", "窗口", "帮助"]);
  });
});
