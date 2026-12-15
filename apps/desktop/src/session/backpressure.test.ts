import { Channel } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useVaultData } from "@/app/data";
import { useApp } from "@/app/store";
import { useTabs } from "@/app/tabs";
import { FRAME_DATA, FRAME_SESSION, FRAME_SKIPPED, type HostView, type TelnetHostView } from "@/ipc/types";

vi.hoisted(() => {
  Object.defineProperty(window, "matchMedia", {
    value: () => ({ matches: false, addEventListener() {} }),
    configurable: true,
  });
  class MockResizeObserver {
    observe = vi.fn();
    disconnect = vi.fn();
  }
  Object.defineProperty(globalThis, "ResizeObserver", {
    value: MockResizeObserver,
    configurable: true,
  });
});

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    element: HTMLElement | null = null;
    textarea: HTMLTextAreaElement | null = null;
    loadAddon = vi.fn();
    attachCustomKeyEventHandler = vi.fn();
    parser = { registerOscHandler: vi.fn() };
    onData = vi.fn();
    onBinary = vi.fn();
    onResize = vi.fn();
    onWriteParsed = vi.fn();
    onCursorMove = vi.fn();
    onScroll = vi.fn();
    open = vi.fn((el: HTMLElement) => {
      this.element = el;
    });
    write = vi.fn();
    paste = vi.fn();
    focus = vi.fn();
    dispose = vi.fn();
    options = {};
    modes = { mouseTrackingMode: "none", applicationCursorKeysMode: false };
    buffer = { active: { viewportY: 0, cursorX: 0, cursorY: 0, baseY: 0, type: "normal", getLine: () => undefined } };
    scrollToLine = vi.fn();
    scrollToBottom = vi.fn();
  },
}));

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    proposeDimensions = vi.fn(() => ({ cols: 80, rows: 24 }));
    fit = vi.fn();
  },
}));

vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss = vi.fn();
    dispose = vi.fn();
  },
}));

const mockedApi = vi.hoisted(() => ({
  ssh_connect: vi.fn(),
  ssh_connect_target: vi.fn(),
  ssh_disconnect: vi.fn(async () => {}),
  ssh_suggestions: vi.fn(async () => null),
  ssh_write: vi.fn(async () => {}),
  local_open: vi.fn(),
  local_close: vi.fn(async () => {}),
  local_write: vi.fn(async () => {}),
  telnet_open: vi.fn(),
  telnet_open_target: vi.fn(),
  telnet_close: vi.fn(async () => {}),
  telnet_write: vi.fn(async () => {}),
  terminal_ack: vi.fn(async () => {}),
  hosts_list: vi.fn<() => Promise<HostView[]>>(async () => []),
  telnet_hosts_list: vi.fn<() => Promise<TelnetHostView[]>>(async () => []),
  recent_targets_list: vi.fn(async () => []),
  command_history_get: vi.fn(async () => []),
  listen: vi.fn(async () => () => {}),
}));

vi.mock("@/ipc/api", async (importActual) => {
  const actual = await importActual<typeof import("@/ipc/api")>();
  return {
    ...actual,
    api: new Proxy(actual.api, {
      get: (target, prop) =>
        prop in mockedApi ? mockedApi[prop as keyof typeof mockedApi] : Reflect.get(target, prop),
    }),
  };
});

import { LiveSession, OUTPUT_ACK_BATCH_BYTES, type TerminalOutput } from "./session";
import { skippedNotice } from "./skipped";

function sessionFrame(sid: string): Uint8Array {
  const bytes = new TextEncoder().encode(sid);
  const frame = new Uint8Array(1 + bytes.length);
  frame[0] = FRAME_SESSION;
  frame.set(bytes, 1);
  return frame;
}

function tagged(tag: number, payload: Uint8Array): Uint8Array {
  const frame = new Uint8Array(1 + payload.length);
  frame[0] = tag;
  frame.set(payload, 1);
  return frame;
}

function dataFrame(length: number, fill = 0x79): Uint8Array {
  const frame = new Uint8Array(1 + length);
  frame[0] = FRAME_DATA;
  frame.fill(fill, 1);
  return frame;
}

async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

function makeHost(): HostView {
  return {
    id: "h1",
    name: "Prod",
    address: "10.0.0.1",
    port: 22,
    username: "ops",
    auth_kind: "password",
    has_password: true,
    key_id: null,
    jump_host_id: null,
    proxy_mode: "device_default",
    proxy_id: null,
    group_id: null,
    tags: [],
    note: "",
    ai_notes: "",
    env: [],
    favorite: false,
    sort: 0,
    updated_at: 0,
    last_connected_at: null,
    os: null,
    show_stats: true,
    dashboard: true,
  };
}

function makeTelnetHost(): TelnetHostView {
  return {
    id: "t1",
    name: "Switch",
    address: "10.0.0.2",
    port: 23,
    username: "admin",
    has_password: false,
    proxy_mode: "device_default",
    proxy_id: null,
    group_id: null,
    tags: [],
    note: "",
    ai_notes: "",
    favorite: false,
    sort: 0,
    updated_at: 0,
    last_connected_at: null,
  };
}

describe("terminal output backpressure and channel resilience", () => {
  const sessions: LiveSession[] = [];
  let container: HTMLDivElement;

  const track = (s: LiveSession) => {
    sessions.push(s);
    return s;
  };

  beforeEach(() => {
    vi.resetAllMocks();
    const host = makeHost();
    const telnet = makeTelnetHost();
    mockedApi.ssh_disconnect.mockResolvedValue(undefined);
    mockedApi.ssh_suggestions.mockResolvedValue(null);
    mockedApi.ssh_write.mockResolvedValue(undefined);
    mockedApi.local_close.mockResolvedValue(undefined);
    mockedApi.local_write.mockResolvedValue(undefined);
    mockedApi.telnet_close.mockResolvedValue(undefined);
    mockedApi.telnet_write.mockResolvedValue(undefined);
    mockedApi.terminal_ack.mockResolvedValue(undefined);
    mockedApi.hosts_list.mockResolvedValue([host]);
    mockedApi.telnet_hosts_list.mockResolvedValue([telnet]);
    mockedApi.recent_targets_list.mockResolvedValue([]);
    mockedApi.command_history_get.mockResolvedValue([]);
    mockedApi.listen.mockResolvedValue(() => {});
    useApp.setState({ phase: "unlocked" });
    useTabs.setState({ tabs: [], active: "home" });
    useVaultData.setState({ hosts: [host], telnetHosts: [telnet] });
    container = document.createElement("div");
    document.body.appendChild(container);
  });

  afterEach(async () => {
    while (sessions.length > 0) {
      await sessions.pop()!.dispose();
    }
    container.remove();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("batches terminal_ack until xterm write callbacks complete enough bytes", async () => {
    let onFrame!: (frame: Uint8Array) => void;
    mockedApi.ssh_connect.mockImplementationOnce(async (_id, _opts, cb) => {
      onFrame = cb;
      onFrame(sessionFrame("sid-1"));
      return "sid-1";
    });

    const pendingCallbacks: Array<() => void> = [];
    const session = track(new LiveSession("tab-ack", { hostId: "h1", target: null }));
    vi.mocked(session.term.write).mockImplementation((_data, cb) => {
      if (cb) pendingCallbacks.push(cb);
    });
    session.attach(container);
    await flush();

    // Deliver 256 KiB in 32 KiB chunks while xterm's callbacks are deferred (minimized window).
    const chunk = 32 * 1024;
    const count = OUTPUT_ACK_BATCH_BYTES / chunk;
    for (let i = 0; i < count; i++) {
      onFrame(dataFrame(chunk));
    }
    expect(pendingCallbacks).toHaveLength(count);
    expect(mockedApi.terminal_ack).not.toHaveBeenCalled();

    // Completing below the batch threshold keeps accumulating without spamming IPC.
    for (let i = 0; i < count - 1; i++) {
      pendingCallbacks[i]!();
    }
    expect(mockedApi.terminal_ack).not.toHaveBeenCalled();

    // Completing the final chunk flushes one batched ACK; invoking it again never double-credits.
    pendingCallbacks[count - 1]!();
    pendingCallbacks[count - 1]!();
    expect(mockedApi.terminal_ack).toHaveBeenCalledTimes(1);
    expect(mockedApi.terminal_ack).toHaveBeenCalledWith("sid-1", OUTPUT_ACK_BATCH_BYTES);
  });

  it("returns byte credits for generation-dropped and disposed frames to the original session", async () => {
    const handlers: Array<(frame: Uint8Array) => void> = [];
    mockedApi.ssh_connect
      .mockImplementationOnce(async (_id, _opts, cb) => {
        handlers.push(cb);
        cb(sessionFrame("sid-old"));
        return "sid-old";
      })
      .mockImplementationOnce(async (_id, _opts, cb) => {
        handlers.push(cb);
        cb(sessionFrame("sid-new"));
        return "sid-new";
      });

    const session = track(new LiveSession("tab-gen", { hostId: "h1", target: null }));
    session.attach(container);
    await flush();
    expect(session.sessionId).toBe("sid-old");

    await session.reconnect(async () => ({ password: null, passphrase: null }));
    await flush();
    expect(session.sessionId).toBe("sid-new");

    vi.mocked(session.term.write).mockClear();
    mockedApi.terminal_ack.mockClear();

    // Stale frames from sid-old are dropped by the generation check, yet still return their credit.
    handlers[0]!(dataFrame(OUTPUT_ACK_BATCH_BYTES));
    expect(session.term.write).not.toHaveBeenCalled();
    expect(mockedApi.terminal_ack).toHaveBeenCalledTimes(1);
    expect(mockedApi.terminal_ack).toHaveBeenCalledWith("sid-old", OUTPUT_ACK_BATCH_BYTES);

    // Late frames arriving after tab disposal also return credits without touching xterm.
    await session.dispose();
    mockedApi.terminal_ack.mockClear();
    handlers[1]!(dataFrame(OUTPUT_ACK_BATCH_BYTES));
    expect(session.term.write).not.toHaveBeenCalled();
    expect(mockedApi.terminal_ack).toHaveBeenCalledTimes(1);
    expect(mockedApi.terminal_ack).toHaveBeenCalledWith("sid-new", OUTPUT_ACK_BATCH_BYTES);
  });

  it("flushes early frame credits once local_open and telnet_open resolve", async () => {
    let resolveLocal!: (sid: string) => void;
    let localFrame!: (frame: Uint8Array) => void;
    mockedApi.local_open.mockImplementationOnce((_shell, _opts, cb) => {
      localFrame = cb;
      return new Promise<string>((resolve) => {
        resolveLocal = resolve;
      });
    });

    const local = track(
      new LiveSession("tab-local-early", {
        hostId: null,
        target: null,
        local: { id: "bash", name: "Bash", kind: "unix" },
      }),
    );
    vi.mocked(local.term.write).mockImplementation((_data, cb) => {
      cb?.();
    });
    local.attach(container);

    // Frames processed before the open promise resolves queue credits until the session id arrives.
    localFrame(dataFrame(OUTPUT_ACK_BATCH_BYTES));
    expect(mockedApi.terminal_ack).not.toHaveBeenCalled();
    resolveLocal("loc-early");
    await flush();
    expect(mockedApi.terminal_ack).toHaveBeenCalledWith("loc-early", OUTPUT_ACK_BATCH_BYTES);

    mockedApi.terminal_ack.mockClear();
    let telnetFrame!: (frame: Uint8Array) => void;
    mockedApi.telnet_open.mockImplementationOnce(async (_hostId, _opts, cb) => {
      telnetFrame = cb;
      cb(sessionFrame("tel-early"));
      return "tel-early";
    });
    const telnet = track(
      new LiveSession("tab-telnet-early", {
        hostId: null,
        target: null,
        telnet: { hostId: "t1" },
      }),
    );
    vi.mocked(telnet.term.write).mockImplementation((_data, cb) => {
      cb?.();
    });
    telnet.attach(container);
    await flush();
    telnetFrame(dataFrame(OUTPUT_ACK_BATCH_BYTES));
    expect(mockedApi.terminal_ack).toHaveBeenCalledWith("tel-early", OUTPUT_ACK_BATCH_BYTES);
  });

  it("sends xterm's cursor report to a local shell before local_open resolves", async () => {
    let localFrame!: (frame: Uint8Array) => void;
    mockedApi.local_open.mockImplementationOnce((_shell, _opts, cb) => {
      localFrame = cb;
      return new Promise<string>(() => {});
    });
    const local = track(
      new LiveSession("tab-local-cpr", {
        hostId: null,
        target: null,
        local: { id: "cmd", name: "Command Prompt", kind: "cmd" },
      }),
    );
    local.attach(container);
    const input = vi.mocked(local.term.onData).mock.calls[0]![0];

    localFrame(sessionFrame("loc-cpr"));
    localFrame(tagged(FRAME_DATA, new TextEncoder().encode("\x1b[6n")));
    input("\x1b[1;1R");
    expect(mockedApi.local_write).toHaveBeenCalledWith("loc-cpr", "\x1b[1;1R");
  });

  it("sends no input while SSH or Telnet connects, nor to an earlier attempt's local shell", async () => {
    const pending = () => new Promise<string>(() => {});
    mockedApi.ssh_connect.mockImplementationOnce((_id, _opts, cb) => {
      cb(sessionFrame("ssh-pending"));
      return pending();
    });
    mockedApi.telnet_open.mockImplementationOnce((_hostId, _opts, cb) => {
      cb(sessionFrame("tel-pending"));
      return pending();
    });
    let localFrame!: (frame: Uint8Array) => void;
    mockedApi.local_open
      .mockImplementationOnce(async (_shell, _opts, cb) => {
        cb(sessionFrame("loc-failed"));
        throw new Error("the shell did not start");
      })
      .mockImplementationOnce((_shell, _opts, cb) => {
        localFrame = cb;
        return pending();
      });

    const ssh = track(new LiveSession("tab-ssh-input", { hostId: "h1", target: null }));
    const telnet = track(new LiveSession("tab-telnet-input", { hostId: null, target: null, telnet: { hostId: "t1" } }));
    const local = track(
      new LiveSession("tab-local-input", {
        hostId: null,
        target: null,
        local: { id: "cmd", name: "Command Prompt", kind: "cmd" },
      }),
    );
    const input = (s: LiveSession) => vi.mocked(s.term.onData).mock.calls[0]![0];
    [ssh, telnet, local].forEach((s) => s.attach(container));
    await flush();
    input(ssh)("\x1b[1;1R");
    input(telnet)("\x1b[1;1R");
    expect(local.status).toBe("failed");
    input(local)("a");

    void local.reconnect(async () => ({ password: null, passphrase: null }));
    await flush();
    input(local)("b");
    localFrame(sessionFrame("loc-restarted"));
    input(local)("c");

    expect(mockedApi.ssh_write).not.toHaveBeenCalled();
    expect(mockedApi.telnet_write).not.toHaveBeenCalled();
    expect(mockedApi.local_write.mock.calls).toEqual([["loc-restarted", "c"]]);
  });

  it("prevents a term.write throw from wedging @tauri-apps/api Channel and still returns credits", async () => {
    const callbacks = new Map<number, (msg: unknown) => void>();
    let nextId = 1;
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      transformCallback: (cb: (msg: unknown) => void) => {
        const id = nextId++;
        callbacks.set(id, cb);
        return id;
      },
      unregisterCallback: (id: number) => {
        callbacks.delete(id);
      },
    };

    // Reproduce the underlying @tauri-apps/api Channel bug: an uncaught throw leaves its index
    // stuck at 0 so index 1 never runs.
    const rawSeen: number[] = [];
    const rawChannel = new Channel<number>((n) => {
      rawSeen.push(n);
      if (n === 0) throw new Error("write data discarded, use flow control to avoid losing data");
    });
    const rawDispatch = callbacks.get(rawChannel.id)!;
    expect(() => rawDispatch({ index: 0, message: 0 })).toThrow("write data discarded");
    rawDispatch({ index: 1, message: 1 });
    expect(rawSeen).toEqual([0]);

    // With LiveSession guarding onFrame, a throw in term.write neither wedges Channel nor leaks
    // credits, and subsequent frames continue arriving normally.
    let onFrame!: (frame: Uint8Array) => void;
    mockedApi.ssh_connect.mockImplementationOnce(async (_id, _opts, cb) => {
      onFrame = cb;
      return "sid-throw";
    });

    const session = track(new LiveSession("tab-throw", { hostId: "h1", target: null }));
    const receivedChunks: number[] = [];
    let shouldThrow = true;
    vi.mocked(session.term.write).mockImplementation((data, cb) => {
      if (data instanceof Uint8Array) {
        if (shouldThrow) {
          shouldThrow = false;
          throw new Error("write data discarded, use flow control to avoid losing data");
        }
        receivedChunks.push(data.length);
        cb?.();
      }
    });
    session.attach(container);
    await flush();

    // An output listener error must also never wedge the channel, and is logged once.
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const boom = new Error("listener boom");
    session.onOutput(() => {
      throw boom;
    });

    const guardedChannel = new Channel<ArrayBuffer>((buf) => onFrame(new Uint8Array(buf)));
    const dispatch = callbacks.get(guardedChannel.id)!;

    const first = dataFrame(OUTPUT_ACK_BATCH_BYTES);
    const second = dataFrame(OUTPUT_ACK_BATCH_BYTES);
    dispatch({ index: 0, message: sessionFrame("sid-throw").buffer });
    expect(() => dispatch({ index: 1, message: first.buffer })).not.toThrow();
    expect(() => dispatch({ index: 2, message: second.buffer })).not.toThrow();

    expect(receivedChunks).toEqual([OUTPUT_ACK_BATCH_BYTES]);
    expect(mockedApi.terminal_ack).toHaveBeenNthCalledWith(1, "sid-throw", OUTPUT_ACK_BATCH_BYTES);
    expect(mockedApi.terminal_ack).toHaveBeenNthCalledWith(2, "sid-throw", OUTPUT_ACK_BATCH_BYTES);
    expect(logged).toHaveBeenCalledTimes(1);
    expect(logged).toHaveBeenCalledWith(boom);
    logged.mockRestore();
  });

  it("writes the notice of skipped output and tells output listeners", async () => {
    let onFrame!: (frame: Uint8Array) => void;
    mockedApi.ssh_connect.mockImplementationOnce(async (_id, _opts, cb) => {
      onFrame = cb;
      cb(sessionFrame("sid-skip"));
      return "sid-skip";
    });
    const session = track(new LiveSession("tab-skip", { hostId: "h1", target: null }));
    session.attach(container);
    await flush();
    const outputs: TerminalOutput[] = [];
    session.onOutput((output) => outputs.push(output));

    const encoder = new TextEncoder();
    // The drop cut 日 (E6 97 A5) after its second byte.
    onFrame(tagged(FRAME_DATA, Uint8Array.of(...encoder.encode("before"), 0xe6, 0x97)));
    onFrame(tagged(FRAME_SKIPPED, encoder.encode("4404019")));
    onFrame(tagged(FRAME_DATA, encoder.encode("本\n")));

    expect(outputs).toEqual(["before", { skipped: 4_404_019 }, "本\n"]);
    const writes = vi.mocked(session.term.write).mock.calls.map(([data]) => data);
    expect(writes).toContainEqual(skippedNotice(4_404_019));
  });
});
