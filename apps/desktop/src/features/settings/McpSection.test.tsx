import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { t } from "@/i18n";
import { api } from "@/ipc/api";
import type { McpServerView } from "@/ipc/types";
import { McpSection } from "./McpSection";
import { McpServerDialog } from "./McpServerDialog";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render(ui: React.ReactNode): HTMLElement {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
  return host;
}

async function until<T>(find: () => T | null | undefined): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

describe("McpSection", () => {
  it("gives the focus back to Add from Template when a dialog opened from its menu closes", async () => {
    const host = render(<McpSection />);
    const button = await until(() => host.querySelector<HTMLButtonElement>("button[aria-haspopup=menu]"));
    act(() => {
      // A click focuses the button first, as it does in the app.
      button.focus();
      button.click();
    });
    const item = [...document.querySelectorAll<HTMLButtonElement>("[role=menuitem]")].find(
      (x) => x.textContent === "GitHub",
    );
    act(() => item?.click());
    expect(document.querySelector("[role=menu]")).toBeNull();
    expect(document.querySelector("[role=dialog]")).not.toBeNull();

    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(document.querySelector("[role=dialog]")).toBeNull();
    expect(document.activeElement).toBe(button);
  });

  it("marks Context7's key as optional until its row is renamed", async () => {
    const host = render(<McpSection />);
    const button = await until(() => host.querySelector<HTMLButtonElement>("button[aria-haspopup=menu]"));
    act(() => button.click());
    const item = [...document.querySelectorAll<HTMLButtonElement>("[role=menuitem]")].find(
      (x) => x.textContent === "Context7",
    );
    act(() => item?.click());
    const value = (key: string) =>
      document.querySelector<HTMLInputElement>(
        `[role=dialog] input[aria-label="${key} ${t("aiSettings.mcp.f.valuePlaceholder")}"]`,
      );
    expect(value("Authorization")?.placeholder).toBe(
      t("aiSettings.mcp.f.optionalPlaceholder", { example: "ctx7sk-…" }),
    );

    const name = [...document.querySelectorAll<HTMLInputElement>("[role=dialog] input")].find(
      (x) => x.value === "Authorization",
    );
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(name, "X-Key");
      name?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(value("X-Key")?.placeholder).toBe("ctx7sk-…");
  });

  it("shows the saved value of the row the user asks for, and saves it untouched", async () => {
    const server = await act(() =>
      api.mcp_server_save({
        id: null,
        name: "files",
        transport: {
          kind: "stdio",
          command: "npx",
          args: [],
          env: [
            { key: "A", value: "first" },
            { key: "B", value: "second" },
          ],
        },
        always_ask: false,
      }),
    );
    let saved: McpServerView | null = null;
    render(<McpServerDialog server={server} otherNames={[]} onClose={() => {}} onSaved={(view) => (saved = view)} />);
    const field = (key: string) =>
      document.querySelector<HTMLInputElement>(`input[aria-label="${key} ${t("aiSettings.mcp.f.valuePlaceholder")}"]`)!;
    act(() => field("B").closest("div")!.querySelector("button")!.click());
    await until(() => field("B").value === "second");
    expect(field("A").value).toBe("");

    act(() => [...document.querySelectorAll("button")].find((b) => b.textContent === t("btn.save"))!.click());
    await until(() => saved);
    expect(await api.mcp_server_show_value(server.id, "B")).toBe("second");
  });

  it("shows an imported value with its line breaks", async () => {
    const pem = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
    const json = JSON.stringify({ mcpServers: { app: { command: "npx", env: { KEY: pem } } } });
    expect(JSON.stringify(await api.mcp_import_preview(json))).not.toContain("abc");
    const [server] = await act(() => api.mcp_import(json));
    render(<McpServerDialog server={server} otherNames={[]} onClose={() => {}} onSaved={() => {}} />);
    const label = `[aria-label="KEY ${t("aiSettings.mcp.f.valuePlaceholder")}"]`;
    const button = document.querySelector(label)!.closest("div")!.querySelector("button")!;
    act(() => button.click());
    expect((await until(() => document.querySelector<HTMLTextAreaElement>(`textarea${label}`))).value).toBe(pem);
  });
});
