import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { runCommand } from "./commands";
import { useApp } from "./store";

describe("runCommand", () => {
  beforeEach(() => useApp.setState({ phase: "unlocked", page: { kind: "keys" } }));
  afterEach(() => document.body.replaceChildren());

  it.each(["search", "newTab"] as const)("leaves the focus to an open dialog on %s", (action) => {
    const before = useApp.getState().searchFocusTick;
    const dialog = document.createElement("div");
    dialog.setAttribute("aria-modal", "true");
    document.body.append(dialog);
    runCommand(action);
    expect(useApp.getState()).toMatchObject({ page: { kind: "keys" }, searchFocusTick: before });

    dialog.remove();
    runCommand(action);
    expect(useApp.getState()).toMatchObject({ page: { kind: "hosts" }, searchFocusTick: before + 1 });
  });
});
