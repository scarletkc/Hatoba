import { beforeEach, describe, expect, it } from "vitest";
import type { RemoteEditView } from "@/ipc/types";
import { useEdits } from "./edits";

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
