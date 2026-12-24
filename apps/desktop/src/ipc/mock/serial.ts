import type { HatobaApi } from "../api";
import { FRAME_CLOSED, FRAME_DATA, type SerialHostView, type SerialPortView } from "../types";
import { FakeConsole } from "./fakeConsole";
import { checkName, checkNotes, delay, fail, frame, liveGroup, sessionStates, type MockDeps } from "./shared";

/** What plays each failure: a port another program has open, and one whose adapter is not plugged in. */
const BUSY_PORT = "COM1";
const PORTS: SerialPortView[] = [
  { path: "COM3", name: "USB-SERIAL CH340" },
  { path: "COM5", name: "Silicon Labs CP210x" },
  { path: BUSY_PORT, name: null },
];

type SerialApi = Pick<
  HatobaApi,
  | "serial_ports"
  | "serial_hosts_list"
  | "serial_host_save"
  | "serial_host_set_port"
  | "serial_host_delete"
  | "serial_host_duplicate"
  | "serial_open"
  | "serial_write"
  | "serial_write_bytes"
  | "serial_send_break"
  | "serial_close"
>;

export function createSerialMock(ctx: MockDeps): SerialApi {
  const { state } = ctx;
  const open = new Map<string, { port: string; device: FakeConsole }>();

  const find = (hid: string) => state.serialHosts.find((h) => h.id === hid) ?? fail("not_found", "host not found");
  const replace = (view: SerialHostView) => {
    state.serialHosts = state.serialHosts.map((h) => (h.id === view.id ? view : h));
  };

  return {
    serial_ports: async () => PORTS.map((p) => ({ ...p })),
    serial_hosts_list: async () => {
      ctx.needUnlocked();
      return state.serialHosts.map((h) => ({ ...h }));
    },
    serial_host_save: async (input) => {
      ctx.needUnlocked();
      checkName(input.name);
      checkNotes(input.ai_notes);
      const { id: hid, ...fields } = input;
      const name = input.name.trim() || input.serial_port;
      if (!name) fail("invalid_input", "name is required", { field: "name" });
      if (!input.baud_rate) fail("invalid_input", "baud rate is required", { field: "baud_rate" });
      const existing = state.serialHosts.find((h) => h.id === hid);
      const view: SerialHostView = {
        ...fields,
        name,
        group_id: liveGroup(state, input.group_id),
        id: existing?.id ?? ctx.id("s"),
        sort: existing?.sort ?? ctx.placeNewHost(),
        updated_at: Date.now(),
        last_connected_at: existing?.last_connected_at ?? null,
      };
      if (existing) replace(view);
      else state.serialHosts = [...state.serialHosts, view];
      ctx.touch();
      return view;
    },
    serial_host_set_port: async (hid, serial_port) => {
      ctx.needUnlocked();
      const view = { ...find(hid), serial_port };
      replace(view);
      return view;
    },
    serial_host_delete: async (hid) => {
      state.serialHosts = state.serialHosts.filter((h) => h.id !== hid);
      ctx.touch();
    },
    serial_host_duplicate: async (hid) => {
      const h = find(hid);
      const copy = {
        ...h,
        id: ctx.id("s"),
        name: `${h.name}-copy`,
        favorite: false,
        sort: ctx.placeNewHost(hid),
        last_connected_at: null,
      };
      state.serialHosts = [...state.serialHosts, copy];
      ctx.touch();
      return copy;
    },
    serial_open: async (hostId, onFrame) => {
      ctx.needUnlocked();
      const host = find(hostId);
      const port = host.serial_port ?? fail("invalid_input", "no serial port chosen", { field: "serial_port" });
      await delay(200);
      if (!PORTS.some((p) => p.path === port)) fail("serial_not_found", `${port}: no such port`);
      if (port === BUSY_PORT || [...open.values()].some((s) => s.port === port))
        fail("serial_busy", `${port}: access denied`);
      const sid = ctx.id("s");
      const device = new FakeConsole({ name: host.name }, (bytes) => onFrame(frame(FRAME_DATA, bytes)));
      open.set(sid, { port, device });
      replace({ ...host, last_connected_at: Date.now() });
      const stateEvt = sessionStates(ctx.emit, sid, hostId);
      setTimeout(() => {
        if (!open.has(sid)) return;
        stateEvt("connected");
        device.start();
      }, 0);
      device.onExit = () => {
        onFrame(frame(FRAME_CLOSED, new Uint8Array()));
        stateEvt("disconnected");
        open.delete(sid);
      };
      return sid;
    },
    serial_write: async (sid, data) => {
      open.get(sid)?.device.input(data);
    },
    serial_write_bytes: async () => {},
    serial_send_break: async (sid) => {
      if (!open.has(sid)) fail("serial_gone", "the port is closed");
    },
    serial_close: async (sid) => {
      open.get(sid)?.device.stop();
      open.delete(sid);
    },
  };
}
