import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

/** What holds a command back: `before` it runs in the backend, or `after`, with its answer on the way. */
const held = vi.hoisted(() => ({
  before: {} as Record<string, Promise<void>>,
  after: {} as Record<string, Promise<void>>,
}));
vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get:
        (target, name: string) =>
        async (...args: unknown[]) => {
          await held.before[name];
          const answer = await (Reflect.get(target, name) as (...a: unknown[]) => Promise<unknown>)(...args);
          await held.after[name];
          return answer;
        },
    }),
  };
});

const { useApp } = await import("@/app/store");
const { t } = await import("@/i18n");
const { api } = await import("@/ipc/api");
const { McpSection } = await import("./McpSection");
const { SkillsSection } = await import("./SkillsSection");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
beforeEach(() => {
  held.before = {};
  held.after = {};
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render(ui: ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

async function until<T>(find: () => T | null | undefined | false): Promise<T> {
  for (let i = 0; i < 300; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

function gate() {
  let open!: () => void;
  const promise = new Promise<void>((r) => (open = r));
  return { promise, open: () => act(async () => open()) };
}

const syncRound = () => act(() => useApp.getState().refreshSynced());
/** Longer than the reads and events under way take. */
const settle = () => act(() => new Promise((r) => setTimeout(r, 50)));
const switchOf = (label: string) => document.querySelector<HTMLButtonElement>(`[role=switch][aria-label="${label}"]`);
const isOn = (label: string) => switchOf(label)?.getAttribute("aria-checked") === "true";

const addSkill = (name: string): Promise<unknown> =>
  api.skill_save({ id: null, name, description: "Reads logs.", enabled: true, body: "Read them.", files: [] });
const addServer = (name: string) =>
  api.mcp_server_save({
    id: null,
    name,
    transport: { kind: "stdio", command: "uvx", args: [], env: [] },
    always_ask: false,
  });

describe.each([
  {
    list: "skills",
    section: () => <SkillsSection builtin={null} />,
    loaded: () => switchOf(t("aiSettings.skills.builtin.enable", { name: "hatoba" })),
    add: addSkill,
    label: (name: string) => t("aiSettings.skills.enable", { name }),
    save: "skill_set_enabled",
  },
  {
    list: "MCP servers",
    section: () => <McpSection />,
    loaded: () => [...document.querySelectorAll("button")].find((b) => b.textContent === t("aiSettings.mcp.import")),
    add: (name: string): Promise<unknown> => addServer(name),
    label: (name: string) => t("aiSettings.mcp.row.enable", { name }),
    save: "mcp_server_set_enabled",
  },
])("the list of $list", ({ section, loaded, add, label, save }) => {
  it("shows what a sync round brought, and never over a switch whose save is on its way", async () => {
    render(section());
    await until(loaded);
    await act(() => add("log-reader"));
    const reader = label("log-reader");
    expect(switchOf(reader)).toBeNull();
    syncRound();
    await until(() => isOn(reader));

    const saving = gate();
    held.before[save] = saving.promise;
    act(() => switchOf(reader)?.click());
    await act(() => add("log-writer"));
    syncRound();
    await settle();
    expect(isOn(reader)).toBe(false);
    await saving.open();
    await until(() => switchOf(label("log-writer")));
    expect(isOn(reader)).toBe(false);
  });
});

describe("a server's status", () => {
  it("stays the one its event brought while the list was read again", async () => {
    render(<McpSection />);
    const server = await act(() => addServer("metrics"));
    syncRound();
    await until(() => switchOf(t("aiSettings.mcp.row.enable", { name: "metrics" })));
    const answer = gate();
    held.after.mcp_server_status = answer.promise;
    syncRound();
    await act(() => api.mcp_server_start(server.id));
    const running = () => document.querySelector("[data-state=running]");
    expect(running()).not.toBeNull();
    await answer.open();
    await settle();
    expect(running()).not.toBeNull();
  });
});
