import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Button, Dialog } from "@hatoba/ui";
import type { RemoteEditView } from "@/ipc/types";

const calls = vi.hoisted(() => [] as unknown[][]);
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: new Proxy(
    {},
    {
      get:
        (_, name) =>
        async (...args: unknown[]) =>
          void calls.push([name, ...args]),
    },
  ),
}));

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { setLocale } = await import("@/i18n");
const { askUnsent, useEdits, useUnsentAsk } = await import("@/session/edits");
const { EditDialogs } = await import("./EditDialogs");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const edit: RemoteEditView = {
  edit_id: "e1",
  tab_id: "tab-1",
  host: "web-01",
  session: "tab",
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
const text = () => document.body.textContent ?? "";
const buttons = () => [...document.body.querySelectorAll("button")].map((b) => b.textContent);
const click = (label: string) =>
  act(async () => [...document.body.querySelectorAll("button")].find((b) => b.textContent === label)!.click());

beforeEach(() => {
  setLocale("en");
  root = createRoot(document.createElement("div"));
});

afterEach(() => {
  act(() => useUnsentAsk.getState().pending?.resolve(null));
  act(() => root.unmount());
  useEdits.setState({ items: {}, deferred: {} });
  calls.length = 0;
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

describe("a file that a reload left in editing", () => {
  const leave = (...edits: Partial<RemoteEditView>[]) => {
    show();
    act(() => {
      for (const change of edits) {
        const left = { ...edit, session: "kept" as const, ...change };
        useEdits.getState().handle({ edit_id: left.edit_id, edit: left });
      }
    });
  };

  it("offers to upload a failed save through its session, with the host and the server's error", async () => {
    leave({ error: "open /etc/nginx/nginx.conf: Permission denied" });
    expect(text()).toContain("Upload the changes to “nginx.conf”?");
    expect(text()).toContain("hasn’t uploaded to web-01 yet");
    expect(text()).toContain("Permission denied");
    expect(focused()).toBe("Upload");
    await click("Upload");
    expect(calls).toEqual([["sftp_edit_upload", "e1", false]]);
  });

  it("offers the editor instead of an upload once its session has ended", async () => {
    leave({ session: "lost" });
    expect(text()).toContain("Can’t upload the changes to “nginx.conf”");
    expect(text()).toContain("The session with web-01 has ended.");
    expect(buttons()).not.toContain("Upload");
    expect(focused()).toBe("Open in Editor");
    await click("Open in Editor");
    expect(calls).toEqual([["sftp_edit_reopen", "e1"]]);
    // The question stays for the answer after the changes are saved elsewhere.
    await click("Discard Changes");
    expect(calls.at(-1)).toEqual(["sftp_edit_stop", "e1", false]);
  });

  it("shows no question after Cancel", async () => {
    leave({});
    await click("Cancel");
    expect(buttons()).toEqual([]);
    expect(calls).toEqual([]);
  });

  it("names the host in the question about a conflict, whose Discard ends the edit", async () => {
    leave({ state: "conflict" });
    expect(text()).toContain("It changed on web-01 after");
    await click("Discard My Changes");
    expect(calls).toEqual([["sftp_edit_stop", "e1", false]]);
  });

  it("names every host in the question at quit", () => {
    show();
    const lost = { ...edit, session: "lost" as const };
    act(() => void askUnsent([lost, { ...lost, edit_id: "e2", host: "db-01" }], false, "quit"));
    expect(text()).toContain("The session with web-01, db-01 has ended.");
  });
});
