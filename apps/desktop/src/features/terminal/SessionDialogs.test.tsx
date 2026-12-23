import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setLocale, t, type Locale } from "@/i18n";
import type { HostKeyPrompt, SerialHostView } from "@/ipc/types";
import { askSerialPort, pushHostKeyPrompt, usePrompts } from "@/session/prompts";
import { SessionDialogs } from "./SessionDialogs";

vi.mock("@/session/listeners", () => ({ startSessionListeners: () => () => {} }));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  usePrompts.setState({ items: [] });
});

function show(prompt: Partial<HostKeyPrompt>, locale: Locale = "en") {
  setLocale(locale);
  pushHostKeyPrompt({
    request_id: "hostkey-test",
    session_id: "session-test",
    host: "demo.example",
    port: 22,
    key_type: "ssh-ed25519",
    fingerprint: "SHA256:received-demo-key",
    kind: "new",
    known_fingerprint: null,
    known_key_type: null,
    ...prompt,
  });
  render();
  return document.querySelector<HTMLElement>("[role=alertdialog]")!;
}

function render() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(<SessionDialogs />));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

describe("host key dialogs", () => {
  it("keeps the first-connection prompt for an unknown host", () => {
    const dialog = show({});
    expect(dialog.textContent).toContain(t("terminal.hostkey.newBody"));
    expect(dialog.textContent).toContain("SHA256:received-demo-key");
  });

  it.each(["en", "zh-CN", "zh-TW", "ja"] as const)(
    "shows the other trusted key when asking to trust a new key type in %s",
    (locale) => {
      const dialog = show({ known_key_type: "ssh-rsa", known_fingerprint: "SHA256:trusted-demo-rsa" }, locale);
      expect(dialog.textContent).toContain(t("terminal.hostkey.additionalTitle", { host: "demo.example", port: 22 }));
      expect(dialog.textContent).toContain(t("terminal.hostkey.additionalBody"));
      expect(document.activeElement?.textContent).toBe(t("btn.cancel"));
      expect(dialog.textContent).toContain("ssh-rsa");
      expect(dialog.textContent).toContain("SHA256:trusted-demo-rsa");
      expect(dialog.textContent).toContain("ssh-ed25519");
      expect(dialog.textContent).not.toContain(t("terminal.hostkey.newBody"));
      expect(dialog.textContent).not.toContain(t("terminal.hostkey.changedTitle"));
    },
  );

  it("keeps the changed-key warning and focuses Disconnect", () => {
    const dialog = show({
      kind: "changed",
      known_key_type: "ssh-ed25519",
      known_fingerprint: "SHA256:trusted-demo-key",
    });
    expect(dialog.textContent).toContain(t("terminal.hostkey.changedTitle"));
    expect(dialog.textContent).toContain("SHA256:trusted-demo-key");
    expect(document.activeElement?.textContent).toBe(t("terminal.hostkey.abort"));
  });

  it.each([
    ["a new", {}],
    ["another", { known_key_type: "ssh-rsa", known_fingerprint: "SHA256:trusted-demo-rsa" }],
    ["a changed", { kind: "changed" }],
  ] as [string, Partial<HostKeyPrompt>][])(
    "tells the port apart from the IPv6 address of %s key's host",
    (_, prompt) => {
      expect(show({ host: "fe80::1", ...prompt }).textContent).toContain("[fe80::1]:22");
    },
  );
});

describe("the serial port dialog", () => {
  const ask = (serial_port: string | null) => {
    setLocale("en");
    const answer = askSerialPort({ id: "s-1", name: "console", serial_port } as SerialHostView);
    render();
    const dialog = document.querySelector<HTMLFormElement>("form[role=dialog]")!;
    return { answer, dialog, connect: dialog.querySelector<HTMLButtonElement>("button[type=submit]")! };
  };
  const type = (input: HTMLInputElement, value: string) =>
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

  it("connects only with a port, and answers with it trimmed", async () => {
    const { answer, dialog, connect } = ask(null);
    expect(dialog.textContent).toContain(t("terminal.serial.title", { name: "console" }));
    const input = dialog.querySelector("input")!;
    expect(document.activeElement).toBe(input);
    type(input, "  ");
    expect(connect.disabled).toBe(true);
    type(input, " /dev/ttyUSB1 ");
    act(() => connect.click());
    await expect(answer).resolves.toBe("/dev/ttyUSB1");
    expect(usePrompts.getState().items).toEqual([]);
  });

  it("starts from the port it has, and answers nothing on Cancel", async () => {
    const { answer, dialog } = ask("COM3");
    expect(dialog.querySelector("input")!.value).toBe("COM3");
    act(() => dialog.querySelector<HTMLButtonElement>("button:not([aria-haspopup]):not([type=submit])")!.click());
    await expect(answer).resolves.toBeNull();
  });
});
