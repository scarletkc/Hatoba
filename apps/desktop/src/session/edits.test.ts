import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteEditView } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  /** The copies that hold a save the server does not have. */
  changed: new Set<string>(),
  uploads: true,
  uploaded: [] as string[],
  stopped: [] as [string, boolean][],
  quits: 0,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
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
    sftp_edit_quit: async () => void backend.quits++,
  },
}));

const { quitEditing, settleUnsent, useEdits, useUnsentAsk } = await import("./edits");

const edit = (edit_id: string, state: RemoteEditView["state"]): RemoteEditView => ({
  edit_id,
  tab_id: "tab-1",
  name: edit_id,
  remote_path: `/etc/${edit_id}`,
  state,
  error: null,
  held: false,
});

beforeEach(() => {
  useEdits.setState({ items: {}, deferred: {} });
  Object.assign(backend, { changed: new Set(), uploads: true, uploaded: [], stopped: [], quits: 0 });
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
    for (const close of [() => settleUnsent("update"), quitEditing]) {
      const closing = close();
      (await asked())!.resolve("upload");
      expect(await closing).toBeFalsy();
    }
    expect(backend).toMatchObject({ stopped: [], quits: 0 });
  });

  it("calls an update off while the user is asked about quitting", async () => {
    editing(edit("e1", "failed"));
    const quitting = quitEditing();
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

  it("quits once every edit has ended", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const quitting = quitEditing();
    const ask = await asked();
    expect(ask!.closing).toBe("quit");
    ask!.resolve("upload");
    await quitting;
    expect(backend).toMatchObject({
      uploaded: ["e2"],
      stopped: [
        ["e1", true],
        ["e2", true],
      ],
      quits: 1,
    });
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
