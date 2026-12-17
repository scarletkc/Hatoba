import { describe, expect, it, vi } from "vitest";
import type { AppMenuEntry } from "@/ipc/types";

// Only the builder is under test, not the hook that reads the app's state.
vi.mock("./store", () => ({ useApp: Object.assign(() => null, { getState: () => ({}) }) }));
vi.mock("./sidebarLayout", () => ({ useSidebarShown: () => true }));

import { menuBar, type MenuBarState } from "./menuBar";

const UNLOCKED: MenuBarState = { unlocked: true, update: null, installing: false, sidebarShown: true, aiOpen: false };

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

  it("leaves only Report a Problem on while locked", () => {
    const on = actions({ ...UNLOCKED, unlocked: false }).filter((e) => e.enabled);
    expect(on.map((e) => e.action)).toEqual(["report"]);
  });

  it("follows the interface's language", () => {
    const bar = menuBar("zh-CN", UNLOCKED);
    expect(bar.submenus.map((sub) => sub.title)).toEqual(["Hatoba", "文件", "编辑", "显示", "窗口", "帮助"]);
  });
});
