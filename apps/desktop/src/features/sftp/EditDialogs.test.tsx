import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteEditView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { setLocale } = await import("@/i18n");
const { askUnsent, useUnsentAsk } = await import("@/session/edits");
const { EditDialogs } = await import("./EditDialogs");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const edit: RemoteEditView = {
  edit_id: "e1",
  tab_id: "tab-1",
  name: "nginx.conf",
  remote_path: "/etc/nginx/nginx.conf",
  state: "failed",
  error: null,
  held: false,
};

let unmount = () => {};
afterEach(() => {
  act(() => useUnsentAsk.getState().pending?.resolve(null));
  unmount();
});

describe("the question about a save that did not upload", () => {
  // Enter on Discard would lose the changes.
  it.each([
    { focus: "Upload", when: "while the session is connected", canUpload: true, locked: false },
    { focus: "Cancel", when: "while the session is disconnected", canUpload: false, locked: false },
    { focus: "Cancel", when: "behind the lock screen", canUpload: false, locked: true },
  ])("starts on $focus $when", ({ focus, canUpload, locked }) => {
    setLocale("en");
    const root = createRoot(document.createElement("div"));
    unmount = () => act(() => root.unmount());
    act(() => root.render(<EditDialogs locked={locked} />));
    act(() => void askUnsent([edit], canUpload, "quit"));
    expect(document.activeElement?.textContent).toBe(focus);
  });
});
