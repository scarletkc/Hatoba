import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteEditView } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  /** The copies that hold a save the server does not have. */
  changed: new Set<string>(),
  uploads: true,
  uploaded: [] as string[],
  stopped: [] as [string, boolean][],
  downloaded: [] as string[],
  /** What a reload left, which the page has not listed yet. */
  left: [] as RemoteEditView[],
  lists: true,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async () => () => {},
    sftp_edit_list: async () => {
      if (!backend.lists) throw new Error("not listed");
      return backend.left;
    },
    sftp_edit_changed: async (id: string) => backend.changed.has(id),
    sftp_edit_upload: async (id: string) => {
      if (!backend.uploads) throw new Error("Permission denied");
      backend.uploaded.push(id);
      backend.changed.delete(id);
    },
    sftp_edit_stop: async (id: string, upload: boolean) => {
      backend.stopped.push([id, upload]);
      if (upload && backend.changed.has(id) && !backend.uploads) return false;
      backend.changed.delete(id);
      return true;
    },
    sftp_edit_discard: async (id: string) => void backend.downloaded.push(id),
  },
}));

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useApp } = await import("@/app/store");
const { useTabs } = await import("@/app/tabs");
const { endAllEdits, heldSaves, leftUnsent, loadEdits, settleSaves, settleUnsent, tabEdits, useEdits, useUnsentAsk } =
  await import("./edits");
await loadEdits();

const edit = (
  edit_id: string,
  state: RemoteEditView["state"],
  session: RemoteEditView["session"] = "tab",
): RemoteEditView => ({
  edit_id,
  tab_id: "tab-1",
  host_id: "h1",
  host: "web-01",
  session,
  name: edit_id,
  remote_path: `/etc/${edit_id}`,
  state,
  error: null,
  held: false,
  partial: false,
});

beforeEach(() => {
  useApp.setState({ phase: "unlocked" });
  useEdits.setState({ items: {}, deferred: {} });
  Object.assign(backend, { changed: new Set(), uploads: true, uploaded: [], stopped: [], downloaded: [], left: [] });
});

describe("closing Hatoba while files are edited", () => {
  /** Their states stay as given, as when the events about them come late. */
  const editing = (...edits: RemoteEditView[]) => {
    useEdits.setState({ items: Object.fromEntries(edits.map((e) => [e.edit_id, e])) });
    for (const e of edits) if (e.state !== "saved") backend.changed.add(e.edit_id);
  };
  const asked = () => vi.waitUntil(() => useUnsentAsk.getState().pending);

  it("asks nothing when every save is on the server", async () => {
    expect(await settleUnsent("update")).toBe(true);
    editing(edit("e1", "saved"));
    expect(await settleUnsent("update")).toBe(true);
    expect(useUnsentAsk.getState().pending).toBeNull();
  });

  it("asks about the saves that did not upload, which Cancel leaves as they are", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const settled = settleUnsent("update");
    const ask = await asked();
    expect(ask).toMatchObject({ closing: "update", canUpload: false, edits: [{ edit_id: "e2" }] });
    ask!.resolve(null);
    expect(await settled).toBe(false);
    expect(backend).toMatchObject({ uploaded: [], stopped: [] });
  });

  it("uploads them and ends no editing, since the update can still fail", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const settled = settleUnsent("update");
    (await asked())!.resolve("upload");
    expect(await settled).toBe(true);
    expect(backend).toMatchObject({ uploaded: ["e2"], stopped: [] });
  });

  it("discards only the saves it asked about", async () => {
    editing(edit("e1", "saved"), edit("e2", "conflict"));
    const settled = settleUnsent("update");
    (await asked())!.resolve("discard");
    expect(await settled).toBe(true);
    expect(backend).toMatchObject({ uploaded: [], stopped: [["e2", false]] });
  });

  it("asks again about a file saved while it asked", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const settled = settleUnsent("update");
    const first = await asked();
    backend.changed.add("e1");
    first!.resolve("upload");
    const second = await asked();
    expect(second!.edits.map((e) => e.edit_id)).toEqual(["e1"]);
    second!.resolve("discard");
    expect(await settled).toBe(true);
    expect(backend).toMatchObject({ uploaded: ["e2"], stopped: [["e1", false]] });
  });

  it("does not upload again what a running upload sent meanwhile", async () => {
    editing(edit("e1", "uploading"));
    const settled = settleUnsent("update");
    const ask = await asked();
    backend.changed.delete("e1");
    ask!.resolve("upload");
    expect(await settled).toBe(true);
    expect(backend.uploaded).toEqual([]);
  });

  it("keeps Hatoba open, and the files edited, while a save can't upload", async () => {
    backend.uploads = false;
    editing(edit("e1", "failed"));
    for (const close of [() => settleUnsent("update"), endAllEdits]) {
      const closing = close();
      (await asked())!.resolve("upload");
      expect(await closing).toBe(false);
    }
    expect(backend.stopped).toEqual([]);
  });

  it("calls an update off while the user is asked about quitting", async () => {
    editing(edit("e1", "failed"));
    const quitting = endAllEdits();
    const ask = await asked();
    expect(await settleUnsent("update")).toBe(false);
    // Also once the save that the question is about has uploaded.
    backend.changed.clear();
    useEdits.setState({ items: { e1: edit("e1", "saved") } });
    expect(await settleUnsent("update")).toBe(false);
    expect(useUnsentAsk.getState().pending).toBe(ask);
    ask!.resolve(null);
    await quitting;
  });

  it("asks about the files whose session has ended by themselves", async () => {
    editing(edit("e1", "pending", "lost"), edit("e2", "failed", "kept"));
    const ended = endAllEdits();
    const first = await asked();
    expect(first).toMatchObject({ canUpload: true, edits: [{ edit_id: "e2" }] });
    first!.resolve("upload");
    const second = await asked();
    expect(second).toMatchObject({ canUpload: false, edits: [{ edit_id: "e1" }] });
    second!.resolve("discard");
    expect(await ended).toBe(true);
    expect(backend.uploaded).toEqual(["e2"]);
  });

  it("asks once behind the lock screen, where nothing can upload", async () => {
    useApp.setState({ phase: "locked" });
    editing(edit("e1", "pending", "lost"), edit("e2", "failed", "kept"));
    const ended = endAllEdits();
    const ask = await asked();
    expect(ask!.edits).toHaveLength(2);
    ask!.resolve("discard");
    expect(await ended).toBe(true);
  });

  it("asks about what a reload left before the page has listed it", async () => {
    vi.resetModules();
    const page = await import("./edits");
    (await import("@/app/store")).useApp.setState({ phase: "unlocked" });
    backend.left = [edit("e1", "failed", "kept")];
    backend.changed.add("e1");
    backend.lists = false;
    await expect(page.settleUnsent("update")).rejects.toThrow("not listed");
    backend.lists = true;
    const settled = page.settleUnsent("update");
    const ask = await vi.waitUntil(() => page.useUnsentAsk.getState().pending);
    expect(ask).toMatchObject({ edits: [{ edit_id: "e1" }] });
    ask!.resolve(null);
    expect(await settled).toBe(false);
  });

  it("ends every edit for quitting, once the saves are settled", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const ended = endAllEdits();
    const ask = await asked();
    expect(ask!.closing).toBe("quit");
    ask!.resolve("upload");
    expect(await ended).toBe(true);
    expect(backend).toMatchObject({
      uploaded: ["e2"],
      stopped: [
        ["e1", true],
        ["e2", true],
      ],
    });
  });
});

describe("the files that a reload left in editing", () => {
  const left = () => leftUnsent(useEdits.getState()).map((e) => e.edit_id);
  const changes = (e: RemoteEditView) => useEdits.getState().handle({ edit_id: e.edit_id, edit: e });

  it("are asked about once their upload has failed or waits", () => {
    changes(edit("saved", "saved", "kept"));
    changes(edit("uploading", "uploading", "kept"));
    changes(edit("of an open tab", "failed"));
    // Each of these has a question of its own.
    changes(edit("conflict", "conflict", "kept"));
    changes({ ...edit("held", "pending", "kept"), held: true });
    expect(left()).toEqual([]);

    changes(edit("uploading", "failed", "kept"));
    changes(edit("waiting", "pending", "kept"));
    expect(left()).toEqual(["uploading", "waiting"]);
  });

  it("are asked about in every state once the session has closed too", () => {
    changes(edit("conflict", "conflict", "lost"));
    changes(edit("failed", "failed", "lost"));
    changes({ ...edit("held", "saved", "lost"), held: true });
    expect(left()).toEqual(["conflict", "failed", "held"]);
  });

  it("are asked about one tab at a time when their saves were held at an unlock", () => {
    const held = () => heldSaves(useEdits.getState()).map((e) => e.edit_id);
    changes({ ...edit("e1", "pending", "kept"), held: true });
    changes({ ...edit("e2", "pending", "kept"), held: true, tab_id: "tab-2", host: "db-01" });
    changes({ ...edit("e3", "pending", "lost"), held: true });
    expect(held()).toEqual(["e1"]);
    // Those of the tabs that are open share one question.
    changes({ ...edit("e4", "pending"), held: true, tab_id: "tab-4" });
    changes({ ...edit("e5", "pending"), held: true, tab_id: "tab-5" });
    expect(held()).toEqual(["e4", "e5"]);
  });

  it("are asked about one tab at a time, whose host the question names", () => {
    changes(edit("e1", "failed", "kept"));
    changes({ ...edit("e2", "failed", "lost"), tab_id: "tab-2", host: "db-01" });
    changes(edit("e3", "failed", "kept"));
    expect(left()).toEqual(["e1", "e3"]);
    changes(edit("e1", "uploading", "kept"));
    changes(edit("e3", "uploading", "kept"));
    expect(left()).toEqual(["e2"]);
  });

  it("are not asked about again after Cancel until a save fails again", () => {
    changes(edit("e1", "failed", "kept"));
    useEdits.getState().defer("e1", true);
    changes(edit("e1", "failed", "lost"));
    expect(left()).toEqual([]);
    changes(edit("e1", "uploading", "kept"));
    changes(edit("e1", "failed", "kept"));
    expect(left()).toEqual(["e1"]);
  });

  it("end on Discard, without the server's file, which no tab goes on editing", async () => {
    await settleSaves([edit("e1", "failed", "kept"), edit("e2", "conflict", "lost")], "discard");
    expect(backend).toMatchObject({
      downloaded: [],
      stopped: [
        ["e1", false],
        ["e2", false],
      ],
    });
  });

  it.each([
    ["kept", true],
    ["lost", false],
  ] as const)("offer to upload when Hatoba closes while their session is %s: %s", async (session, canUpload) => {
    changes(edit("e1", "failed", session));
    const closing = settleUnsent("quit");
    const ask = await vi.waitUntil(() => useUnsentAsk.getState().pending);
    expect(ask).toMatchObject({ canUpload, edits: [{ edit_id: "e1" }] });
    ask!.resolve(null);
    expect(await closing).toBe(false);
  });

  it("are listed with a new session's own on the same host, whatever its name is now", () => {
    const own = { ...edit("e1", "saved"), tab_id: "tab-2", host: "renamed" };
    const namesake = { ...edit("e2", "failed", "kept"), host_id: "h2", host: "renamed" };
    const items = { e1: own, e2: namesake, e3: edit("e3", "failed", "kept"), e4: edit("e4", "failed") };
    expect(tabEdits(items, "tab-2", ["h1"]).map((e) => e.edit_id)).toEqual(["e1", "e3"]);
    // Closing that session ends only its own.
    expect(tabEdits(items, "tab-2").map((e) => e.edit_id)).toEqual(["e1"]);
  });
});

describe("discarding a save held at an unlock in an open tab", () => {
  beforeEach(() => {
    const id = useTabs.getState().openSession({ hostId: "h1", target: null }, "web-01");
    useTabs.getState().update(id, { status: "connected" });
    return () => useTabs.getState().closeTab(id);
  });
  const held = () => ({ ...edit("e1", "failed"), tab_id: useTabs.getState().tabs[0].id, held: true });

  it("gets the server's file and goes on editing", async () => {
    await settleSaves([held()], "discard");
    expect(backend).toMatchObject({ downloaded: ["e1"], stopped: [] });
  });

  it("ends editing when an upload left the server's file incomplete", async () => {
    await settleSaves([{ ...held(), partial: true }], "discard");
    expect(backend).toMatchObject({ downloaded: [], stopped: [["e1", false]] });
  });
});

describe("useEdits.load", () => {
  it("keeps edits updated, added, or removed by live events while sftp_edit_list was in flight", () => {
    const liveSaved = edit("e1", "saved");
    const liveNew = edit("e3", "uploading");
    useEdits.getState().handle({ edit_id: "e1", edit: liveSaved });
    useEdits.getState().handle({ edit_id: "e2", edit: null });
    useEdits.getState().handle({ edit_id: "e3", edit: liveNew });

    // Stale snapshot arrived after those events: e1 still uploading, e2 still present, e4 untouched.
    useEdits
      .getState()
      .load([edit("e1", "uploading"), edit("e2", "saved"), edit("e4", "saved")], new Set(["e1", "e2", "e3"]));

    const items = useEdits.getState().items;
    expect(items.e1).toBe(liveSaved);
    expect(items.e2).toBeUndefined();
    expect(items.e3).toBe(liveNew);
    expect(items.e4?.state).toBe("saved");
  });
});
