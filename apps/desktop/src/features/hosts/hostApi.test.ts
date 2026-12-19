import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView, SerialHostView, TelnetHostView } from "@/ipc/types";

const mockedApi = vi.hoisted(() => ({
  host_duplicate: vi.fn(),
  telnet_host_duplicate: vi.fn(),
  serial_host_duplicate: vi.fn(),
  host_copy_password: vi.fn(async () => {}),
  telnet_host_copy_password: vi.fn(async () => {}),
}));

const connectHost = vi.hoisted(() => vi.fn(async () => {}));
const connectTelnetHost = vi.hoisted(() => vi.fn());
const connectSerialHost = vi.hoisted(() => vi.fn(async () => {}));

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

vi.mock("@/session/connect", () => ({ connectHost, connectTelnetHost, connectSerialHost }));

import { hostApi } from "./hostApi";

function sshHost(overrides: Partial<HostView> = {}): HostView {
  return {
    id: "ssh-1",
    name: "Prod",
    address: "10.0.0.1",
    port: 22,
    username: "ops",
    auth_kind: "password",
    has_password: true,
    key_id: null,
    group_id: null,
    tags: [],
    favorite: false,
    sort: 0,
    jump_host_id: null,
    proxy_mode: "device_default",
    proxy_id: null,
    note: "",
    ai_notes: "",
    updated_at: 0,
    last_connected_at: null,
    os: null,
    show_stats: false,
    dashboard: true,
    env: [],
    ...overrides,
  };
}

function telnetHost(overrides: Partial<TelnetHostView> = {}): TelnetHostView {
  return {
    id: "tel-1",
    name: "Core Switch",
    address: "10.0.0.2",
    port: 23,
    username: "admin",
    has_password: true,
    group_id: null,
    tags: [],
    favorite: false,
    sort: 0,
    proxy_mode: "device_default",
    proxy_id: null,
    note: "",
    ai_notes: "",
    updated_at: 0,
    last_connected_at: null,
    ...overrides,
  };
}

describe("hostApi", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("dispatches SSH host actions and formats SSH address strings", async () => {
    const h = sshHost();
    const ops = hostApi(h);
    expect(ops.editRoute("g1")).toEqual({ kind: "host-edit", hostId: "ssh-1", groupId: null, back: "g1" });
    expect(ops.addressText?.()).toBe("ops@10.0.0.1");
    expect(hostApi(sshHost({ port: 2222, username: "" })).addressText?.()).toBe("10.0.0.1 -p 2222");

    await ops.connect();
    await ops.duplicate();
    await ops.copyPassword?.();

    expect(connectHost).toHaveBeenCalledWith("ssh-1");
    expect(mockedApi.host_duplicate).toHaveBeenCalledWith("ssh-1");
    expect(mockedApi.host_copy_password).toHaveBeenCalledWith("ssh-1");
  });

  it("dispatches Telnet host actions and formats Telnet address strings", async () => {
    const h = telnetHost();
    const ops = hostApi(h);
    expect(ops.editRoute(null)).toEqual({ kind: "telnet-edit", hostId: "tel-1", groupId: null, back: null });
    expect(ops.addressText?.()).toBe("10.0.0.2");
    expect(hostApi(telnetHost({ port: 2323 })).addressText?.()).toBe("10.0.0.2 2323");

    await ops.connect();
    await ops.duplicate();
    await ops.copyPassword?.();

    expect(connectTelnetHost).toHaveBeenCalledWith("tel-1");
    expect(mockedApi.telnet_host_duplicate).toHaveBeenCalledWith("tel-1");
    expect(mockedApi.telnet_host_copy_password).toHaveBeenCalledWith("tel-1");
  });

  it("dispatches serial host actions, which have no address or password to copy", async () => {
    const ops = hostApi({ id: "ser-1", name: "Console", baud_rate: 9600, serial_port: "COM3" } as SerialHostView);
    expect(ops.editRoute(null)).toEqual({ kind: "serial-edit", hostId: "ser-1", groupId: null, back: null });
    expect(ops.addressText).toBeUndefined();
    expect(ops.copyPassword).toBeUndefined();

    await ops.connect();
    await ops.duplicate();

    expect(connectSerialHost).toHaveBeenCalledWith("ser-1");
    expect(connectHost).not.toHaveBeenCalled();
    expect(mockedApi.serial_host_duplicate).toHaveBeenCalledWith("ser-1");
  });
});
