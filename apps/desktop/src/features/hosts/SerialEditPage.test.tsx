import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SerialHostView } from "@/ipc/types";
import type { HostDraft } from "@/lib/hostDraft";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const mockApi = {
  workspace_snapshot: vi.fn(async () => ({
    hosts: [],
    telnet_hosts: [],
    serial_hosts: [] as SerialHostView[],
    groups: [],
    tags: [],
    keys: [],
    proxies: [],
    snippets: [],
  })),
  serial_ports: vi.fn(async () => [{ path: "COM3", name: "USB-SERIAL CH340" }]),
  serial_host_save: vi.fn(),
  serial_host_delete: vi.fn(),
};

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: mockApi,
}));

const { t } = await import("@/i18n");
const { appError } = await import("@/ipc/api");
const { useVaultData } = await import("@/app/data");
const { useApp } = await import("@/app/store");
const { HostEditPage } = await import("./HostEditPage");
const { SerialEditPage } = await import("./SerialEditPage");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SERIAL_HOST: SerialHostView = {
  id: "s-1",
  name: "router-console",
  baud_rate: 19200,
  data_bits: 7,
  parity: "even",
  stop_bits: 2,
  flow_control: "software",
  serial_port: "COM3",
  group_id: "g-1",
  tags: ["network"],
  favorite: true,
  sort: 0,
  note: "rack 4",
  ai_notes: "",
  updated_at: 1,
  last_connected_at: null,
};

/** Shows the editor the app is on, as the workspace does. */
function Editor() {
  const page = useApp((st) => st.page);
  if (page.kind === "serial-edit") return <SerialEditPage {...page} />;
  return page.kind === "host-edit" ? <HostEditPage {...page} /> : null;
}

let unmount: (() => void) | null = null;

function mount(hostId: string | null) {
  useApp.setState({ page: { kind: "serial-edit", hostId, groupId: null, back: "g-1" } });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  act(() => root.render(<Editor />));
  unmount = () => {
    root.unmount();
    container.remove();
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.serial_host_save.mockResolvedValue(SERIAL_HOST);
  useVaultData.setState({ hosts: [], telnetHosts: [], serialHosts: [SERIAL_HOST], groups: [], tags: [], keys: [] });
});

afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

const input = (id: string) => document.getElementById(id) as HTMLInputElement;

function setInput(id: string, value: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input(id), value);
    input(id).dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const clickText = (label: string) =>
  act(async () => {
    const found = [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);
    if (!found) throw new Error(`no button ${label}`);
    found.click();
  });

describe("SerialEditPage", () => {
  it("saves a new host at 9600 8N1", async () => {
    mount(null);
    setInput("serial-serialPort", " COM5 ");
    await clickText(t("btn.save"));
    expect(mockApi.serial_host_save).toHaveBeenCalledWith({
      id: null,
      name: "",
      baud_rate: 9600,
      data_bits: 8,
      parity: "none",
      stop_bits: 1,
      flow_control: "none",
      serial_port: "COM5",
      group_id: null,
      tags: [],
      favorite: false,
      note: "",
      ai_notes: "",
    });
    expect(useApp.getState().page).toEqual({ kind: "hosts", group: "g-1" });
  });

  it("keeps every setting of a saved host that is not changed, and clears the port", async () => {
    mount(SERIAL_HOST.id);
    setInput("serial-serialPort", "");
    await clickText(t("btn.save"));
    const { sort: _s, updated_at: _u, last_connected_at: _l, ...fields } = SERIAL_HOST;
    expect(mockApi.serial_host_save).toHaveBeenCalledWith({ ...fields, serial_port: null });
  });

  it("needs a name or a port, and a baud rate above 0", async () => {
    mount(null);
    for (const rate of ["", "0", "9600.5", "fast", "4294967296"]) {
      setInput("serial-baudRate", rate);
      await clickText(t("btn.save"));
      expect(document.body.textContent).toContain(t("hosts.err.baudRateInvalid"));
    }
    expect(document.body.textContent).toContain(t("hosts.err.serialName"));
    expect(document.activeElement?.id).toBe("serial-name");
    expect(mockApi.serial_host_save).not.toHaveBeenCalled();
  });

  it("puts a problem the backend finds on its field", async () => {
    mount(SERIAL_HOST.id);
    mockApi.serial_host_save.mockRejectedValueOnce(appError("invalid_input", "bad port", { field: "serial_port" }));
    await clickText(t("btn.save"));
    expect(document.activeElement?.id).toBe("serial-serialPort");
    setInput("serial-serialPort", "COM5");
    expect(document.body.textContent).not.toContain(t("err.invalid_input"));
    expect(document.activeElement?.id).toBe("serial-serialPort");
    expect(useApp.getState().page.kind).toBe("serial-edit");
  });

  it("offers the ports this device has now", async () => {
    mount(null);
    await act(async () =>
      document.querySelector<HTMLButtonElement>(`[aria-label="${t("hosts.serial.choosePort")}"]`)!.click(),
    );
    const item = document.querySelector<HTMLButtonElement>("[role=menu] button")!;
    expect(item.textContent).toContain("USB-SERIAL CH340");
    act(() => item.click());
    expect(input("serial-serialPort").value).toBe("COM3");
  });

  it("brings back what SSH has no field for after a switch there and back", async () => {
    mount(null);
    setInput("serial-name", "console");
    setInput("serial-serialPort", "COM5");
    setInput("serial-baudRate", "115200");
    await clickText("SSH");
    expect(useApp.getState().page.kind).toBe("host-edit");
    expect(input("host-name").value).toBe("console");
    setInput("host-address", "10.0.0.1");

    await clickText(t("hosts.serial"));
    expect(input("serial-serialPort").value).toBe("COM5");
    expect(input("serial-baudRate").value).toBe("115200");

    await clickText("SSH");
    expect(input("host-address").value).toBe("10.0.0.1");
  });

  it("brings back what only SSH has a field for after a switch there and back", async () => {
    mount(null);
    const ssh = { authKind: "key", keyId: "k-1", jumpHostId: "h-1", env: [{ uid: 1, name: "LANG", value: "C" }] };
    const draft = { name: "web", tags: [], note: "", aiNotes: "", favorite: false, ssh } as HostDraft;
    act(() => useApp.setState({ page: { kind: "host-edit", hostId: null, groupId: null, back: null, draft } }));
    await clickText(t("hosts.auth.agent"));

    await clickText(t("hosts.serial"));
    expect(useApp.getState().page.kind).toBe("serial-edit");
    await clickText("SSH");
    expect(useApp.getState().page).toMatchObject({ kind: "host-edit", draft: { ssh: { ...ssh, authKind: "agent" } } });
    const method = [...document.querySelectorAll("[role=radio]")].find((b) => b.textContent === t("hosts.auth.agent"));
    expect(method?.getAttribute("aria-checked")).toBe("true");
    expect([...document.querySelectorAll("input")].map((i) => i.value)).toContain("LANG");
  });
});
