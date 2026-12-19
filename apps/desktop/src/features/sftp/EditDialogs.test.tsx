import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Button, Dialog } from "@hatoba/ui";
import type { RemoteEditView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { setLocale } = await import("@/i18n");
const { askUnsent, useEdits, useUnsentAsk } = await import("@/session/edits");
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

let root: ReturnType<typeof createRoot>;
const show = ({ locked = false, updating = false } = {}) =>
  act(() =>
    root.render(
      <>
        <EditDialogs locked={locked} />
        {updating && <Dialog title="Updating" actions={<Button autoFocus>Cancel Update</Button>} />}
      </>,
    ),
  );
const focused = () => document.activeElement?.textContent;

beforeEach(() => {
  setLocale("en");
  root = createRoot(document.createElement("div"));
});

afterEach(() => {
  act(() => useUnsentAsk.getState().pending?.resolve(null));
  act(() => root.unmount());
  useEdits.setState({ items: {} });
});

describe("the question about a save that did not upload", () => {
  // Enter on Discard would lose the changes.
  it.each([
    { focus: "Upload", when: "while the session is connected", canUpload: true, locked: false },
    { focus: "Cancel", when: "while the session is disconnected", canUpload: false, locked: false },
    { focus: "Cancel", when: "behind the lock screen", canUpload: false, locked: true },
  ])("starts on $focus $when", ({ focus, canUpload, locked }) => {
    show({ locked });
    act(() => void askUnsent([edit], canUpload, "quit"));
    expect(focused()).toBe(focus);
  });

  it("starts again, on Cancel, when Hatoba locks behind it", () => {
    show();
    act(() => void askUnsent([edit], true, "quit"));
    show({ locked: true });
    expect(focused()).toBe("Cancel");
  });

  // The tray and the macOS menu bar start an update while a question is open.
  it.each([
    { open: "a save made while locked", ask: () => useEdits.setState({ items: { e1: { ...edit, held: true } } }) },
    { open: "Stop Editing", ask: () => void askUnsent([edit], true) },
  ])("opens above the update's dialog, not in the place of the question about $open", ({ ask }) => {
    show();
    act(ask);
    show({ updating: true });
    expect(focused()).toBe("Cancel Update");
    act(() => void askUnsent([edit], true, "update"));
    expect(document.body.lastElementChild?.textContent).toContain("nginx.conf");
    expect(focused()).toBe("Upload");
  });
});
