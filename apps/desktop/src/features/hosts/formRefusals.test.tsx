import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { act, type ReactElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView, KeyView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const save = vi.fn();
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { host_save: save, telnet_host_save: save, serial_host_save: save, forward_save: save },
}));

const { t } = await import("@/i18n");
const { appError } = await import("@/ipc/api");
const { useVaultData } = await import("@/app/data");
const D = await import("@/ipc/mock/data");
const { HostEditPage } = await import("./HostEditPage");
const { TelnetEditPage } = await import("./TelnetEditPage");
const { SerialEditPage } = await import("./SerialEditPage");
const { ForwardDialog } = await import("./ForwardDialog");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const KEY: KeyView = D.KEYS[0];
const HOST: HostView = { ...D.HOSTS[0], auth_kind: "key", key_id: KEY.id, jump_host_id: null, group_id: null };
const TELNET = { ...D.TELNET_HOSTS[0], proxy_mode: "direct" as const, proxy_id: null };
const SERIAL = D.SERIAL_HOSTS[0];
const FORWARD = { ...D.FORWARDS[0], kind: "local" as const };

/** The fields of each form that Rust can refuse when it saves. */
const FORMS: Record<string, { form: ReactElement; fields: string[] }> = {
  SSH: {
    form: <HostEditPage hostId={HOST.id} groupId={null} back={null} />,
    fields: ["name", "address", "port", "key_id", "jump_host_id", "proxy_id", "ai_notes"],
  },
  Telnet: {
    form: <TelnetEditPage hostId={TELNET.id} groupId={null} back={null} />,
    fields: ["name", "address", "port", "username", "password", "proxy_id", "ai_notes"],
  },
  serial: {
    form: <SerialEditPage hostId={SERIAL.id} groupId={null} back={null} />,
    fields: ["name", "serial_port", "baud_rate", "ai_notes"],
  },
  "port forward": {
    form: <ForwardDialog hostId={HOST.id} forward={FORWARD} onClose={() => {}} onSaved={() => {}} />,
    fields: ["name", "bind_address", "dest_host", "dest_port"],
  },
};

/** The other refusals in the same Rust files. */
const ELSEWHERE = [
  // `validateEnvRows` and `envTooLarge` hold every rule Rust has, so the form never sends what it refuses.
  "env",
  // The whole host is too large to sync: no field of its own, so a toast says it.
  "host",
  // The form has only the valid choices.
  "data_bits",
  "stop_bits",
  // Groups are saved in a dialog of their own, which can't choose a parent.
  "parent_id",
];

let mount: (form: ReactElement) => void;
let unmount: (() => void) | null = null;
beforeEach(() => {
  useVaultData.setState({
    hosts: [HOST],
    telnetHosts: [TELNET],
    serialHosts: [SERIAL],
    keys: [KEY],
    groups: [],
    proxies: [],
    tags: [],
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  mount = (form) => act(() => root.render(form));
  unmount = () => {
    root.unmount();
    container.remove();
  };
});
afterEach(() => {
  act(() => unmount?.());
  save.mockReset();
});

const clickSave = () =>
  act(async () =>
    [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === t("btn.save"))!.click(),
  );
/** What the form says at its fields: a line above them all is not one of these. */
const problems = () =>
  [...document.querySelectorAll('[role="alert"]')]
    .filter((alert) => alert.parentElement?.tagName !== "FORM")
    .map((alert) => alert.textContent);

function type(label: string, value: string) {
  const { htmlFor } = [...document.querySelectorAll("label")].find((l) => l.textContent === label)!;
  const input = document.getElementById(htmlFor) as HTMLInputElement;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("what Rust refuses in a form", () => {
  it.each(Object.entries(FORMS).flatMap(([name, { fields }]) => fields.map((field) => [name, field])))(
    "%s form: %s is explained at its field",
    async (name, field) => {
      mount(FORMS[name].form);
      save.mockRejectedValueOnce(appError("invalid_input", "", { field }));
      await clickSave();
      expect(save).toHaveBeenCalledTimes(1);
      expect(problems()).toHaveLength(1);
      expect(problems()).not.toContain(t("err.invalid_input"));
    },
  );

  it("has a place in one of the forms, for every field the Rust side names", () => {
    const commands = resolve(dirname(fileURLToPath(import.meta.url)), "../../../src-tauri/src/commands");
    const named = ["hosts.rs", "telnet.rs", "serial.rs", "forwards.rs"].flatMap((file) => {
      const [code] = readFileSync(resolve(commands, file), "utf8").split("#[cfg(test)]");
      return [...code.matchAll(/(?:AppError::invalid|checked_address)\(\s*"(\w+)"/g)].map((m) => m[1]);
    });
    expect(named).toContain("dest_host");
    const known = [...Object.values(FORMS).flatMap((f) => f.fields), ...ELSEWHERE];
    expect(named.filter((field) => !known.includes(field))).toEqual([]);
  });

  it("is refused by the form itself for a pasted command and a name over the limit", async () => {
    const labels: Record<string, { name: string; addresses: string[] }> = {
      SSH: { name: t("hosts.f.name"), addresses: [t("hosts.f.address")] },
      Telnet: { name: t("hosts.f.name"), addresses: [t("hosts.f.address")] },
      serial: { name: t("hosts.f.name"), addresses: [] },
      "port forward": { name: t("hosts.fwd.f.name"), addresses: [t("hosts.fwd.f.local"), t("hosts.fwd.f.dest")] },
    };
    for (const [form, { name, addresses }] of Object.entries(labels)) {
      mount(FORMS[form].form);
      type(name, "x".repeat(129));
      for (const address of addresses) type(address, "10.0.0.5 2222");
      await clickSave();
      expect(problems(), form).toEqual([
        t("hosts.err.nameTooLong", { n: 128 }),
        ...addresses.map(() => t("hosts.err.addressInvalid")),
      ]);
    }
    expect(save).not.toHaveBeenCalled();
  });
});
