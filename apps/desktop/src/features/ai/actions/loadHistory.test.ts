import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView } from "@/ipc/types";

const list = vi.fn<() => Promise<AiConversationView[]>>();
const rename = vi.fn<(id: string, title: string) => Promise<AiConversationView>>();
const pin = vi.fn<(id: string, pinned: boolean) => Promise<AiConversationView>>();
const remove = vi.fn<(id: string) => Promise<void>>();
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    ai_conversations_list: () => list(),
    ai_conversation_rename: (id: string, title: string) => rename(id, title),
    ai_conversation_pin: (id: string, pinned: boolean) => pin(id, pinned),
    ai_conversation_delete: (id: string) => remove(id),
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { deleteConversation, loadHistory, pinConversation, renameConversation } = await import("./conversations");
const { useAi } = await import("../store");

const conversation = (id: string, change: Partial<AiConversationView> = {}): AiConversationView => ({
  id,
  title: id,
  host_id: null,
  quick_target: null,
  origin: null,
  local: null,
  pinned: false,
  context_start: null,
  effort: null,
  created_at: 0,
  updated_at: 0,
  last_activity: 0,
  ...change,
});
const a = conversation("a");
const b = conversation("b");

/** Each list read waits for its answer, in the order the reads began. */
let reads: { answer: (list: AiConversationView[]) => void; fail: () => void }[];

beforeEach(() => {
  reads = [];
  list.mockReset();
  list.mockImplementation(
    () => new Promise((answer, reject) => reads.push({ answer, fail: () => reject(new Error("read failed")) })),
  );
  rename.mockImplementation((id, title) => Promise.resolve(conversation(id, { title })));
  pin.mockImplementation((id, pinned) => Promise.resolve(conversation(id, { pinned })));
  remove.mockResolvedValue();
  useAi.setState({ history: null, historyFailed: false, slots: {} });
});

describe("overlapping reads of the history", () => {
  it("keeps the newer list when the older read ends last", async () => {
    const older = loadHistory();
    const newer = loadHistory();
    reads[1].answer([a, b]);
    await newer;
    reads[0].answer([a]);
    await older;
    expect(useAi.getState().history).toEqual([a, b]);
  });

  it("ignores the failure of an older read", async () => {
    const older = loadHistory();
    const newer = loadHistory();
    reads[1].answer([a]);
    await newer;
    reads[0].fail();
    await older;
    expect(useAi.getState()).toMatchObject({ history: [a], historyFailed: false });
  });

  it("settles an overtaken read only once the newer list shows", async () => {
    const settled = vi.fn();
    const older = loadHistory().then(() => {
      settled();
      return useAi.getState().history;
    });
    void loadHistory();
    reads[0].answer([a]);
    await new Promise((resolve) => setTimeout(resolve));
    expect(settled).not.toHaveBeenCalled();
    reads[1].answer([a, b]);
    expect(await older).toEqual([a, b]);
  });
});

describe("a conversation changed while the history is read", () => {
  it.each([
    ["rename", () => renameConversation("a", "Renamed"), [conversation("a", { title: "Renamed" }), b]],
    ["pin", () => pinConversation("a", true), [conversation("a", { pinned: true }), b]],
    ["delete", () => deleteConversation("a"), [b]],
  ])("keeps the %s and reads the list again", async (_name, change, changed) => {
    useAi.setState({ history: [a, b] });
    const read = loadHistory();
    await change();
    reads[0].answer([a, b]);
    await vi.waitFor(() => expect(reads).toHaveLength(2));
    expect(useAi.getState().history).toEqual(changed);
    const added = conversation("c");
    reads[1].answer([added, ...changed]);
    await read;
    expect(useAi.getState().history).toEqual([added, ...changed]);
  });
});
