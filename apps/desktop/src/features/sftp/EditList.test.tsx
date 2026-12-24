import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import type { HostView, RemoteEditView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { useVaultData } = await import("@/app/data");
const { useEdits } = await import("@/session/edits");
const { EditList } = await import("./EditList");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  useEdits.setState({ items: {} });
  useVaultData.setState({ hosts: [] });
});

const left = (edit_id: string, host_id: string): RemoteEditView => ({
  edit_id,
  tab_id: "tab-before",
  host_id,
  host: host_id,
  remote_path: `/etc/${edit_id}`,
  name: edit_id,
  state: "conflict",
  error: null,
  held: false,
  partial: false,
  session: "kept",
});

it("shows a saved host the files left by a quick connection to its address", () => {
  const saved = { id: "h1", address: "web.example", port: 22, username: "deploy" } as HostView;
  useVaultData.setState({ hosts: [saved, { ...saved, id: "h2", username: "root" }] });
  const items = [
    left("own.conf", "h1"),
    left("quick.conf", "deploy@web.example:22"),
    left("other-user.conf", "root@web.example:22"),
    left("other-host.conf", "h2"),
  ];
  useEdits.setState({ items: Object.fromEntries(items.map((e) => [e.edit_id, e])) });

  const host = document.createElement("div");
  const root = createRoot(host);
  act(() => root.render(<EditList tabId="tab-now" hostId="h1" />));
  unmount = () => root.unmount();

  expect(host.textContent).toContain("own.conf");
  expect(host.textContent).toContain("quick.conf");
  expect(host.textContent).not.toContain("other-");
});
