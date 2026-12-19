import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteEditView } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  stopped: [] as [string, boolean][],
  uploads: true,
  quits: 0,
}));

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    sftp_edit_changed: async () => false,
    sftp_edit_stop: async (id: string, upload: boolean) => {
      backend.stopped.push([id, upload]);
      return !upload || backend.uploads;
    },
    sftp_edit_quit: async () => void backend.quits++,
  },
}));

const { endAllEdits, quitEditing, useEdits, useUnsentAsk } = await import("./edits");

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
  Object.assign(backend, { stopped: [], uploads: true, quits: 0 });
});

describe("closing Hatoba while files are edited", () => {
  const editing = (...edits: RemoteEditView[]) =>
    useEdits.setState({ items: Object.fromEntries(edits.map((e) => [e.edit_id, e])) });
  const asked = () => vi.waitUntil(() => useUnsentAsk.getState().pending);

  it("asks nothing when every save is on the server", async () => {
    expect(await endAllEdits("update")).toBe(true);
    editing(edit("e1", "saved"));
    expect(await endAllEdits("update")).toBe(true);
    expect(useUnsentAsk.getState().pending).toBeNull();
    expect(backend.stopped).toEqual([["e1", true]]);
  });

  it("asks about a save that did not upload, and ends no editing when that is cancelled", async () => {
    editing(edit("e1", "saved"), edit("e2", "failed"));
    const ended = endAllEdits("update");
    const ask = await asked();
    expect(ask).toMatchObject({ closing: "update", canUpload: false, edits: [{ edit_id: "e2" }] });
    ask!.resolve(null);
    expect(await ended).toBe(false);
    expect(backend.stopped).toEqual([]);
  });

  it("discards only the saves it asked about", async () => {
    editing(edit("e1", "saved"), edit("e2", "conflict"));
    const ended = endAllEdits("update");
    (await asked())!.resolve("discard");
    expect(await ended).toBe(true);
    expect(backend.stopped).toEqual([
      ["e1", true],
      ["e2", false],
    ]);
  });

  it("keeps Hatoba open while a save can't upload", async () => {
    backend.uploads = false;
    editing(edit("e1", "failed"));
    for (const close of [() => endAllEdits("update"), quitEditing]) {
      const closing = close();
      (await asked())!.resolve("upload");
      expect(await closing).toBeFalsy();
    }
    expect(backend.quits).toBe(0);
  });

  it("quits once every edit has ended", async () => {
    editing(edit("e1", "failed"));
    const quitting = quitEditing();
    expect((await asked())!.closing).toBe("quit");
    useUnsentAsk.getState().pending!.resolve("upload");
    await quitting;
    expect(backend.quits).toBe(1);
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
