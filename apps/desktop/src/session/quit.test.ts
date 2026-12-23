import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteEditView } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  /** Whether the copy holds a save the server does not have. */
  changed: false,
  stopped: [] as string[],
  quits: 0,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async () => () => {},
    sftp_edit_list: async () => [],
    sftp_edit_changed: async () => backend.changed,
    sftp_edit_upload: async () => {
      throw new Error("Permission denied");
    },
    sftp_edit_stop: async (id: string) => {
      backend.changed = false;
      backend.stopped.push(id);
      return true;
    },
    app_quit_confirmed: async () => void backend.quits++,
  },
}));

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { askUnsent, loadEdits, useEdits, useUnsentAsk } = await import("./edits");
const { askTrayOrQuit, quitAnyway, quitHeld, settleForUpdate, stopAsking, useQuitAsk } = await import("./quit");
await loadEdits();

const UNSENT: RemoteEditView = {
  edit_id: "e1",
  tab_id: "tab-1",
  host_id: "h1",
  host: "web-01",
  session: "tab",
  name: "nginx.conf",
  remote_path: "/etc/nginx/nginx.conf",
  state: "failed",
  error: null,
  held: false,
  partial: false,
};

const aboutWork = () => useQuitAsk.getState().pending;
const aboutFiles = () => useUnsentAsk.getState().pending;
const settled = () => new Promise((resolve) => setTimeout(resolve));

function editingUnsent() {
  useEdits.setState({ items: { e1: UNSENT } });
  backend.changed = true;
}

beforeEach(() => {
  stopAsking();
  useApp.setState({ phase: "unlocked" });
  useEdits.setState({ items: {}, deferred: {} });
  Object.assign(backend, { changed: false, stopped: [], quits: 0 });
});

describe("quitting", () => {
  it("goes through when nothing would be lost", async () => {
    useEdits.setState({ items: { e1: { ...UNSENT, state: "saved" } } });
    quitHeld([]);
    await vi.waitUntil(() => backend.quits === 1);
    expect(backend.stopped).toEqual(["e1"]);
    expect(aboutWork()).toBeNull();
    expect(aboutFiles()).toBeNull();
  });

  it("asks about the assistant's work, then about the files, and quits after both answers", async () => {
    editingUnsent();
    quitHeld(["c1", "c2"]);
    await settled();
    expect(aboutWork()).toEqual({ tray: false, conversations: ["c1", "c2"] });
    expect(aboutFiles()).toBeNull();

    const quitting = quitAnyway();
    expect(aboutWork()).toBeNull();
    const files = await vi.waitUntil(aboutFiles);
    expect(files.closing).toBe("quit");
    expect(backend.quits).toBe(0);
    files.resolve("discard");
    await quitting;
    expect(backend.quits).toBe(1);
  });

  it("keeps Hatoba open and the files in editing while the assistant's work is asked about", async () => {
    editingUnsent();
    quitHeld(["c1"]);
    stopAsking();
    await settled();
    expect(backend).toMatchObject({ stopped: [], quits: 0 });
  });

  it("stays open when the question about the files is cancelled or a save can't upload", async () => {
    editingUnsent();
    for (const choice of [null, "upload"] as const) {
      const quitting = quitAnyway();
      (await vi.waitUntil(aboutFiles)).resolve(choice);
      await quitting;
    }
    expect(backend.quits).toBe(0);
  });

  it("shows one question at a time, the newest", async () => {
    const closingTab = askUnsent([UNSENT], true);
    quitHeld(["c1"]);
    expect(await closingTab).toBeNull();
    expect(aboutFiles()).toBeNull();

    askTrayOrQuit(["c1"]);
    expect(aboutWork()).toEqual({ tray: true, conversations: ["c1"] });
    quitHeld([]);
    expect(aboutWork()).toBeNull();
    await vi.waitUntil(() => backend.quits === 1);
  });
});

describe("an update that is ready to install", () => {
  it.each([
    ["quitting", quitHeld],
    ["the close button", askTrayOrQuit],
  ])("is called off while the question of %s names unfinished work, with none of its own on top", async (_, ask) => {
    editingUnsent();
    ask(["c1"]);
    expect(await settleForUpdate()).toBe(false);
    expect(aboutWork()?.conversations).toEqual(["c1"]);
    expect(aboutFiles()).toBeNull();
  });

  it("is called off when such a question opens while the copies are read, before it asks about them", async () => {
    editingUnsent();
    const updating = settleForUpdate();
    quitHeld(["c1"]);
    expect(await updating).toBe(false);
    expect(aboutFiles()).toBeNull();
    expect(backend.stopped).toEqual([]);
  });

  it("is called off when such a question opens while its files are settled", async () => {
    editingUnsent();
    const updating = settleForUpdate();
    (await vi.waitUntil(aboutFiles)).resolve("discard");
    quitHeld(["c1"]);
    expect(await updating).toBe(false);
  });

  it("goes on behind the close button's question when nothing is unfinished", async () => {
    askTrayOrQuit([]);
    expect(await settleForUpdate()).toBe(true);
  });
});

describe("the lock, which stops the assistant", () => {
  it("takes back the question about its work without quitting", async () => {
    quitHeld(["c1"]);
    useApp.setState({ phase: "locked" });
    expect(aboutWork()).toBeNull();
    await settled();
    expect(backend.quits).toBe(0);
  });

  it("leaves the close button's question without the conversations", () => {
    askTrayOrQuit(["c1"]);
    useApp.setState({ phase: "locked" });
    expect(aboutWork()).toEqual({ tray: true, conversations: [] });
  });

  it("keeps a request that was on its way from naming a conversation", async () => {
    useApp.setState({ phase: "locked" });
    askTrayOrQuit(["c1"]);
    expect(aboutWork()).toEqual({ tray: true, conversations: [] });
    quitHeld(["c1"]);
    expect(aboutWork()).toBeNull();
    await vi.waitUntil(() => backend.quits === 1);
  });
});
