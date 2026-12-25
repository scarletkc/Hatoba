import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConversationView, ClosePromptEvent, LocalPrefs, PackageManager, TrayMenuInput } from "@/ipc/types";

const backend = vi.hoisted(() => ({
  prompt: null as ((event: ClosePromptEvent) => void) | null,
  trayUpdate: null as (() => void) | null,
  calls: [] as string[],
  menus: [] as TrayMenuInput[],
  conversations: [] as AiConversationView[],
}));

const app = vi.hoisted(() => ({
  phase: "unlocked",
  info: { package_manager: null as PackageManager | null, installs_on_quit: false },
  prefs: { close_action: "ask", appearance: "dark" } as Partial<LocalPrefs>,
  saved: [] as Partial<LocalPrefs>[],
  setPrefs: async (prefs: Partial<LocalPrefs>) => {
    backend.calls.push("save");
    app.saved.push(prefs);
  },
  openSettings: (open: boolean, tab?: string) => void backend.calls.push(`settings:${open}:${tab}`),
}));
const watchers = vi.hoisted(() => new Set<(st: typeof app, before: typeof app) => void>());

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    listen: async (event: string, handler: () => void) => {
      if (event === "window://close-prompt") backend.prompt = handler;
      if (event === "tray://update") backend.trayUpdate = handler;
      return () => {
        if (event === "window://close-prompt") backend.prompt = null;
        if (event === "tray://update") backend.trayUpdate = null;
      };
    },
    update_download: async () => void backend.calls.push("download"),
    update_install: () => {
      backend.calls.push("install");
      return new Promise(() => {});
    },
    window_hide_to_tray: async () => void backend.calls.push("hide"),
    app_quit: async () => void backend.calls.push("quit"),
    app_quit_confirmed: async () => void backend.calls.push("quit confirmed"),
    tray_set_menu: async (menu: TrayMenuInput) => void backend.menus.push(menu),
    sftp_edit_list: async () => [],
    ai_conversations_list: async () => backend.conversations,
  },
}));

vi.mock("./store", () => ({
  useApp: Object.assign((select: (st: typeof app) => unknown) => select(app), {
    getState: () => app,
    subscribe: (watcher: (st: typeof app, before: typeof app) => void) => watchers.add(watcher),
  }),
}));

import { useAi } from "@/features/ai/store";
import { quitHeld, stopAsking } from "@/session/quit";
import { ClosePrompt, useTrayMenu } from "./ClosePrompt";
import { useUpdate } from "./update";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
beforeEach(() => {
  backend.prompt = null;
  backend.trayUpdate = null;
  backend.calls = [];
  backend.menus = [];
  app.phase = "unlocked";
  app.info.package_manager = null;
  app.saved = [];
  useUpdate.setState({ result: null, install: null, asked: null, checking: false, waiting: null });
  stopAsking();
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

async function render(ui: React.ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

const button = (text: string) =>
  [...document.querySelectorAll<HTMLElement>("button")].find((b) => b.textContent === text) ?? null;

async function click(el: HTMLElement | null) {
  expect(el).not.toBeNull();
  await act(async () => el!.click());
}

async function ask(conversations: string[] = []) {
  await act(async () => backend.prompt!({ conversations }));
}

const dialog = () => document.querySelector("[role=alertdialog]");

describe("ClosePrompt", () => {
  it("shows only when the backend asks", async () => {
    await render(<ClosePrompt />);
    expect(document.querySelector("[role=alertdialog]")).toBeNull();
    await ask();
    expect(document.querySelector("[role=alertdialog]")?.textContent).toContain("Minimize Hatoba to the tray?");
  });

  it("minimizes to the tray without changing the pref", async () => {
    await render(<ClosePrompt />);
    await ask();
    await click(button("Minimize to Tray"));
    expect(backend.calls).toEqual(["hide"]);
    expect(document.querySelector("[role=alertdialog]")).toBeNull();
  });

  it("stores a remembered choice before quitting", async () => {
    await render(<ClosePrompt />);
    await ask();
    await click(document.querySelector<HTMLElement>("[role=checkbox]"));
    await click(button("Quit Hatoba"));
    expect(backend.calls).toEqual(["save", "quit"]);
    expect(app.saved).toEqual([{ close_action: "quit", appearance: "dark" }]);
  });

  it("asks again without the box ticked after a cancel", async () => {
    await render(<ClosePrompt />);
    await ask();
    await click(document.querySelector<HTMLElement>("[role=checkbox]"));
    await click(button("Cancel"));
    expect(backend.calls).toEqual([]);
    await ask();
    expect(document.querySelector("[role=checkbox]")?.getAttribute("aria-checked")).toBe("false");
  });
});

describe("while the assistant works", () => {
  const TITLE = "Fix the nginx 502";

  beforeEach(() => {
    backend.conversations = [{ id: "c1", title: TITLE } as AiConversationView];
    useAi.setState({ history: backend.conversations });
  });

  async function lock() {
    const before = { ...app };
    app.phase = "locked";
    await act(async () => watchers.forEach((watcher) => watcher(app, before)));
  }

  it("names the conversations in the close button's question, and quits without a second one", async () => {
    await render(<ClosePrompt />);
    await ask(["c1", "new"]);
    expect(document.activeElement?.textContent).toBe("Minimize to Tray");
    expect([...dialog()!.querySelectorAll("li")].map((li) => li.textContent)).toEqual([TITLE, "Untitled conversation"]);
    await click(button("Quit Hatoba"));
    expect(backend.calls).toEqual(["quit confirmed"]);
  });

  it("names a conversation whose turn started before the page reloaded", async () => {
    useAi.setState({ history: null });
    // Loads with the workspace, which can outlast the wait on a busy machine.
    await import("@/features/ai/actions/conversations");
    await render(<ClosePrompt />);
    await act(async () => quitHeld(["c1"]));
    await vi.waitFor(() => expect(dialog()?.textContent).toContain(TITLE));
  });

  it("asks before quitting, with Cancel as the default", async () => {
    await render(<ClosePrompt />);
    await act(async () => quitHeld(["c1"]));
    expect(dialog()?.textContent).toContain(TITLE);
    expect(document.activeElement?.textContent).toBe("Cancel");
    await click(button("Cancel"));
    expect(dialog()).toBeNull();
    expect(backend.calls).toEqual([]);

    await act(async () => quitHeld(["c1"]));
    await click(button("Quit Anyway"));
    expect(dialog()).toBeNull();
    expect(backend.calls).toEqual(["quit confirmed"]);
  });

  it("starts on Cancel also when quitting is asked over the close button's question", async () => {
    await render(<ClosePrompt />);
    await ask(["c1"]);
    await act(async () => quitHeld(["c1"]));
    expect(document.querySelectorAll("[role=alertdialog]")).toHaveLength(1);
    expect(document.activeElement?.textContent).toBe("Cancel");
  });

  it("shows no conversation's title over the lock screen", async () => {
    await render(<ClosePrompt />);
    await act(async () => quitHeld(["c1"]));
    await lock();
    expect(dialog()).toBeNull();

    app.phase = "unlocked";
    await ask(["c1"]);
    expect(dialog()?.textContent).toContain(TITLE);
    await lock();
    expect(dialog()?.textContent).not.toContain(TITLE);
    expect(backend.calls).toEqual([]);
    // The backend decides again: the lock ended what the question was about.
    await click(button("Quit Hatoba"));
    expect(backend.calls).toEqual(["quit"]);
  });
});

describe("useTrayMenu", () => {
  function Menu() {
    useTrayMenu();
    return null;
  }

  const found = (version: string) => ({
    current_version: "0.1.0",
    update: {
      version,
      notes: null,
      published_at: null,
      release_url: `https://github.com/scarletkc/Hatoba/releases/tag/v${version}`,
    },
  });

  it("labels the menu in the app's language and enables Lock only while unlocked", async () => {
    app.phase = "locked";
    await render(<Menu />);
    expect(backend.menus).toEqual([
      {
        open: "Open Hatoba",
        lock: "Lock",
        quit: "Quit Hatoba",
        can_lock: false,
        update: null,
        can_update: false,
        forwards: "Port Forwarding",
        copy_address: "Copy Address",
        stop_forward: "Stop",
        on_server: "{addr} on the server",
        socks_proxy: "SOCKS proxy",
        appearance: "dark",
      },
    ]);
  });

  it("offers a newer release", async () => {
    await render(<Menu />);
    await act(async () => useUpdate.setState({ result: found("0.2.0") }));
    expect(backend.menus.at(-1)).toMatchObject({ update: "Update to v0.2.0", can_update: true });
    await act(async () => useUpdate.setState({ install: { kind: "starting" } }));
    expect(backend.menus.at(-1)).toMatchObject({ update: "Downloading v0.2.0…", can_update: false });
    await act(async () => useUpdate.setState({ install: null, waiting: "0.2.0" }));
    expect(backend.menus.at(-1)).toMatchObject({ update: "Restart and Update to v0.2.0" });
    await act(async () => useUpdate.setState({ result: { current_version: "0.2.0", update: null } }));
    expect(backend.menus.at(-1)).toMatchObject({ update: null });
  });

  it("installs when the update item is clicked", async () => {
    useUpdate.setState({ result: found("0.2.0") });
    await render(<Menu />);
    await act(async () => backend.trayUpdate!());
    // The confirmation's code loads with the workspace, which can outlast the wait on a busy machine.
    await import("./UpdateDialog");
    await vi.waitFor(() => expect(backend.calls).toEqual(["download", "install"]));
  });

  it.each([
    ["about quitting", () => quitHeld(["c1"])],
    ["of the close button", () => backend.prompt!({ conversations: [] })],
  ])("takes the place of the question %s", async (_, open) => {
    useUpdate.setState({ result: found("0.2.0") });
    await render(
      <>
        <ClosePrompt />
        <Menu />
      </>,
    );
    await act(async () => open());
    expect(dialog()).not.toBeNull();
    await act(async () => backend.trayUpdate!());
    expect(dialog()).toBeNull();
  });

  it("only opens Settings → About when a package manager installed Hatoba", async () => {
    app.info.package_manager = "scoop";
    useUpdate.setState({ result: found("0.2.0") });
    await render(<Menu />);
    expect(backend.menus.at(-1)).toMatchObject({ update: "Update to v0.2.0", can_update: true });
    await act(async () => backend.trayUpdate!());
    expect(backend.calls).toEqual(["settings:true:about"]);
  });

  it("ignores the update item while the vault is locked", async () => {
    app.phase = "locked";
    useUpdate.setState({ result: found("0.2.0") });
    await render(<Menu />);
    await act(async () => backend.trayUpdate!());
    expect(backend.calls).toEqual([]);
  });
});
