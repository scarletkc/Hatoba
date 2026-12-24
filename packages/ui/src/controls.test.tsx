import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NameField } from "./controls";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render(selectTo?: number) {
  const calls = { onSave: vi.fn(), onCancel: vi.fn(), returnFocus: vi.fn(), onRowKey: vi.fn() };
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      <div onKeyDown={calls.onRowKey}>
        <NameField
          initial="nginx.conf"
          label="Name"
          selectTo={selectTo}
          onSave={calls.onSave}
          onCancel={calls.onCancel}
          returnFocus={calls.returnFocus}
        />
      </div>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return { input: host.querySelector("input")!, ...calls };
}

const press = (input: HTMLElement, key: string) =>
  act(() => void input.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));

describe("NameField", () => {
  it("starts with the whole name selected, or only its start", () => {
    const whole = render().input;
    expect(document.activeElement).toBe(whole);
    expect([whole.selectionStart, whole.selectionEnd]).toEqual([0, 10]);
    act(() => unmount?.());
    const start = render(5).input;
    expect([start.selectionStart, start.selectionEnd]).toEqual([0, 5]);
  });

  it("saves once on Enter and gives the focus back, without the row seeing the key", () => {
    const { input, onSave, onCancel, returnFocus, onRowKey } = render();
    returnFocus.mockImplementation(() => input.blur());
    press(input, "Enter");
    expect(onSave.mock.calls).toEqual([["nginx.conf", true]]);
    expect(returnFocus).toHaveBeenCalledOnce();
    expect(onCancel).not.toHaveBeenCalled();
    expect(onRowKey).not.toHaveBeenCalled();
  });

  it("saves when the focus leaves it, where it stays", () => {
    const { input, onSave, returnFocus } = render();
    act(() => input.blur());
    expect(onSave.mock.calls).toEqual([["nginx.conf", false]]);
    expect(returnFocus).not.toHaveBeenCalled();
  });

  it("saves nothing after Escape, whose blur comes last", () => {
    const { input, onSave, onCancel, returnFocus } = render();
    returnFocus.mockImplementation(() => input.blur());
    press(input, "Escape");
    expect(onCancel).toHaveBeenCalledOnce();
    expect(onSave).not.toHaveBeenCalled();
  });
});
