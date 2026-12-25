import { act, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView, TestResult } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const mockApi = {
  workspace_snapshot: vi.fn(async () => ({
    hosts: [] as HostView[],
    telnet_hosts: [],
    serial_hosts: [],
    groups: [],
    tags: [],
    keys: [],
    proxies: [],
    snippets: [],
  })),
  host_save: vi.fn(),
  host_delete: vi.fn(),
  host_show_password: vi.fn(async () => "s3cret pw"),
  ssh_test: vi.fn(),
};

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: mockApi,
}));

const { t } = await import("@/i18n");
const { appError } = await import("@/ipc/api");
const { useVaultData } = await import("@/app/data");
const { useApp } = await import("@/app/store");
const { useHostsUi } = await import("./ui");
const { ConfirmHost, ToastHost } = await import("@hatoba/ui");
const { HostEditPage } = await import("./HostEditPage");
const { answerSecret, usePrompts } = await import("@/session/prompts");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const HOST: HostView = {
  id: "h-1",
  name: "prod-api",
  address: "10.0.0.1",
  port: 22,
  username: "deploy",
  auth_kind: "agent",
  has_password: false,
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
  env: [],
  updated_at: 1,
  last_connected_at: null,
  os: null,
  show_stats: false,
  dashboard: true,
};

let unmount: (() => void) | null = null;

function mount(hostId: string | null = HOST.id, back: string | null = "g-1") {
  useApp.setState({ page: { kind: "host-edit", hostId, groupId: null, back } });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = (shown: boolean) =>
    act(() =>
      root.render(
        <StrictMode>
          {shown && <HostEditPage hostId={hostId} groupId={null} back={back} />}
          <ConfirmHost />
          <ToastHost />
        </StrictMode>,
      ),
    );
  render(true);
  unmount = () => {
    root.unmount();
    container.remove();
  };
  /** As a page or a terminal tab in front of it does: the toasts stay. */
  return { hideEditor: () => render(false) };
}

beforeEach(() => {
  vi.clearAllMocks();
  mockApi.workspace_snapshot.mockResolvedValue({
    hosts: [HOST],
    telnet_hosts: [],
    serial_hosts: [],
    groups: [],
    tags: [],
    keys: [],
    proxies: [],
    snippets: [],
  });
  mockApi.host_save.mockResolvedValue(HOST);
  mockApi.host_delete.mockResolvedValue(undefined);
  useVaultData.setState({ hosts: [HOST], telnetHosts: [], groups: [], keys: [], proxies: [], tags: [] });
});

afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function setInput(id: string, value: string) {
  const input = document.getElementById(id) as HTMLInputElement;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function flush() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);

describe("HostEditPage", () => {
  it("saves with Ctrl+S and navigates back", async () => {
    mount();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "s", ctrlKey: true, cancelable: true }));
    });
    expect(mockApi.host_save).toHaveBeenCalledTimes(1);
    expect(useApp.getState().page).toEqual({ kind: "hosts", group: "g-1" });
  });

  it("goes back on Escape when clean, and stays when changed", () => {
    mount();
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(useApp.getState().page).toEqual({ kind: "hosts", group: "g-1" });

    act(() => unmount?.());
    mount();
    setInput("host-name", "renamed");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(useApp.getState().page).toMatchObject({ kind: "host-edit", hostId: HOST.id });
  });

  describe("with a saved password", () => {
    const field = () => document.getElementById("host-password") as HTMLInputElement;
    const eye = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;
    const show = () => act(async () => eye(t("field.show")).click());
    const save = async () => {
      await act(async () => button(t("btn.save"))!.click());
      return mockApi.host_save.mock.calls[0][0].password;
    };

    beforeEach(() => {
      useVaultData.setState({ hosts: [{ ...HOST, auth_kind: "password", has_password: true }] });
      mount();
    });

    it("loads it only to show it, and drops it once hidden", async () => {
      expect(mockApi.host_show_password).not.toHaveBeenCalled();
      expect(field().value).toBe("");
      await show();
      expect(mockApi.host_show_password).toHaveBeenCalledWith(HOST.id);
      expect([field().type, field().value]).toEqual(["text", "s3cret pw"]);

      act(() => eye(t("field.hide")).click());
      expect([field().type, field().value]).toEqual(["password", ""]);
      await show();
      expect(await save()).toBeNull();
    });

    it("saves what is typed over it", async () => {
      await show();
      setInput("host-password", "s3cret pw2");
      expect(field().value).toBe("s3cret pw2");
      expect(await save()).toBe("s3cret pw2");
    });

    it("hides a shown one when sync changes the host", async () => {
      await show();
      expect(field().value).toBe("s3cret pw");
      act(() =>
        useVaultData.setState({
          hosts: [{ ...HOST, auth_kind: "password", has_password: true, updated_at: HOST.updated_at + 1 }],
        }),
      );
      expect([field().type, field().value]).toEqual(["password", ""]);
      expect(await save()).toBeNull();
    });

    it("saves none when it is shown and emptied", async () => {
      await show();
      setInput("host-password", "");
      expect(field().placeholder).toBe(t("hosts.f.passwordPlaceholder"));
      expect(await save()).toBe("");
    });

    it("saves none when its dots are deleted", async () => {
      act(() => void field().dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", bubbles: true })));
      expect(field().placeholder).toBe(t("hosts.f.passwordPlaceholder"));
      expect(await save()).toBe("");
    });

    it("does not show one that arrives after the user typed another", async () => {
      let arrive = (_: string) => {};
      mockApi.host_show_password.mockReturnValueOnce(new Promise((r) => (arrive = r)));
      await show();
      setInput("host-password", "new");
      await act(async () => arrive("s3cret pw"));
      setInput("host-password", "");
      expect([field().type, field().value]).toEqual(["password", ""]);
    });
  });

  it("asks for confirmation before deleting", async () => {
    mount();
    act(() => {
      button(t("hosts.delete"))!.click();
    });
    await flush();
    expect(document.querySelector("[role=alertdialog]")?.textContent).toContain(
      t("hosts.deleteTitle", { name: HOST.name }),
    );
    expect(mockApi.host_delete).not.toHaveBeenCalled();

    await act(async () => {
      button(t("btn.delete"))!.click();
    });
    expect(mockApi.host_delete).toHaveBeenCalledWith(HOST.id);
    expect(useApp.getState().page).toEqual({ kind: "hosts", group: "g-1" });
  });

  it("validates address and port before saving", async () => {
    mount();
    setInput("host-address", "   ");
    setInput("host-port", "99999");
    await act(async () => {
      button(t("btn.save"))!.click();
    });
    expect(mockApi.host_save).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain(t("hosts.err.addressRequired"));
    expect(document.body.textContent).toContain(t("hosts.err.portInvalid"));
  });

  it("says that the host's key and jump host were deleted, and takes a deleted group for none", async () => {
    const gone = { auth_kind: "key", key_id: "k-gone", jump_host_id: "h-gone", group_id: "g-gone" } as const;
    useVaultData.setState({ hosts: [{ ...HOST, ...gone }] });
    mount();
    const picked = (label: string) => document.querySelector(`button[aria-label="${label}"]`)!.textContent;
    expect(picked(t("hosts.f.key"))).toBe(t("hosts.f.keyDeleted"));
    expect(picked(t("hosts.f.jump"))).toBe(t("hosts.f.jumpDeleted"));
    expect(picked(t("hosts.f.group"))).toBe(t("hosts.f.none"));

    await act(async () => button(t("btn.save"))!.click());
    expect(mockApi.host_save).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain(t("hosts.err.keyDeleted"));
    expect(document.body.textContent).toContain(t("hosts.err.jumpDeleted"));
  });

  it("maps backend field errors and handles host/too-large and generic save errors", async () => {
    mount();
    mockApi.host_save.mockRejectedValueOnce(appError("invalid_input", "bad name", { field: "name" }));
    await act(async () => {
      button(t("btn.save"))!.click();
    });
    const reason = t("hosts.err.nameTooLong", { n: 128 });
    expect(document.querySelector("[role=status]")!.textContent).not.toContain(reason);
    expect(document.body.textContent).toContain(reason);
    expect(document.activeElement?.id).toBe("host-name");

    mockApi.host_save.mockRejectedValueOnce(appError("invalid_input", "too large", { field: "host" }));
    await act(async () => {
      button(t("btn.save"))!.click();
    });
    expect(document.body.textContent).toContain(t("hosts.err.tooLarge"));

    mockApi.host_save.mockRejectedValueOnce(appError("io", "disk error"));
    await act(async () => {
      button(t("btn.save"))!.click();
    });
    expect(document.body.textContent).toContain(t("err.io"));
  });

  describe("when a save or a delete is slow", () => {
    const KEYS = { kind: "keys" } as const;
    beforeEach(() => useHostsUi.setState({ selection: ["h-2"] }));

    /** Saves the host and returns how the save ends. */
    function startSave() {
      let resolve!: (host: HostView) => void;
      let reject!: (err: unknown) => void;
      mockApi.host_save.mockReturnValueOnce(
        new Promise<HostView>((res, rej) => {
          resolve = res;
          reject = rej;
        }),
      );
      act(() => button(t("btn.save"))!.click());
      return { done: () => act(async () => resolve(HOST)), fail: (err: unknown) => act(async () => reject(err)) };
    }

    it("leaves the user on the page they went to, with the list read again", async () => {
      const { hideEditor } = mount();
      const { done } = startSave();
      act(() => useApp.getState().navigate(KEYS));
      hideEditor();
      await done();
      expect(mockApi.workspace_snapshot).toHaveBeenCalledTimes(1);
      expect(useApp.getState().page).toEqual(KEYS);
      expect(useHostsUi.getState().selection).toEqual(["h-2"]);
    });

    it("leaves the editor behind a terminal tab, so Home shows the saved host", async () => {
      const { hideEditor } = mount();
      const { done } = startSave();
      hideEditor();
      await done();
      expect(useApp.getState().page).toEqual({ kind: "hosts", group: "g-1" });
      expect(useHostsUi.getState().selection).toEqual([HOST.id]);
    });

    it("says in a toast that the host was not saved once its editor is gone", async () => {
      const { hideEditor } = mount();
      const { fail } = startSave();
      hideEditor();
      await fail(appError("invalid_input", "bad name", { field: "name" }));
      const reason = t("hosts.err.nameTooLong", { n: 128 });
      expect(document.body.textContent).toContain(t("hosts.err.notSaved", { reason }));
    });

    it("leaves the user on the page they went to after a delete", async () => {
      const { hideEditor } = mount();
      let resolve!: () => void;
      mockApi.host_delete.mockReturnValueOnce(new Promise<void>((r) => (resolve = r)));
      act(() => button(t("hosts.delete"))!.click());
      await flush();
      await act(async () => button(t("btn.delete"))!.click());
      act(() => useApp.getState().navigate(KEYS));
      hideEditor();
      await act(async () => resolve());
      expect(useApp.getState().page).toEqual(KEYS);
    });
  });

  describe("while a connection test runs", () => {
    /** Tests the connection and returns how the server answers. */
    function startTest() {
      let resolve!: (result: TestResult) => void;
      mockApi.ssh_test.mockReturnValueOnce(new Promise<TestResult>((r) => (resolve = r)));
      act(() => button(t("hosts.test"))!.click());
      return (latency_ms: number) =>
        act(async () => resolve({ ok: true, latency_ms, host_key_verified: true, error: null }));
    }
    const status = () => document.querySelector("[class*=testResult]")?.textContent ?? null;

    it("drops the answer to connection settings changed since, and can test the new ones at once", async () => {
      mount();
      const answerFirst = startTest();
      expect(status()).toBe(t("hosts.test.running"));

      setInput("host-address", "10.0.0.2");
      expect(status()).toBeNull();
      expect(button(t("hosts.test"))!.disabled).toBe(false);
      await answerFirst(11);
      expect(status()).toBeNull();

      const answerSecond = startTest();
      expect(mockApi.ssh_test).toHaveBeenLastCalledWith(
        expect.objectContaining({ address: "10.0.0.2" }),
        expect.anything(),
      );
      await answerSecond(22);
      expect(status()).toContain("22 ms");
    });

    it("doesn't take a slow test of the old settings for the one that runs", async () => {
      mount();
      const answerFirst = startTest();
      setInput("host-port", "2222");
      const answerSecond = startTest();
      await answerFirst(11);
      expect(status()).toBe(t("hosts.test.running"));
      await answerSecond(22);
      expect(status()).toContain("22 ms");
    });

    it("asks for a password the host lacks and tests with it, or stops when the question is cancelled", async () => {
      mount();
      const lacksPassword = appError("ssh", "", { ssh_kind: "password_missing", host: HOST.name });
      const answer = async (value: string | null) => {
        const asked = usePrompts.getState().items.find((i) => i.kind === "secret")!;
        expect(asked.request).toMatchObject({ kind: "password", hostName: "prod-api", target: "deploy@10.0.0.1:22" });
        await act(async () => answerSecret(asked, value));
      };

      mockApi.ssh_test.mockRejectedValueOnce(lacksPassword);
      const answerTest = startTest();
      await flush();
      await answer("pw");
      expect(mockApi.ssh_test).toHaveBeenLastCalledWith(expect.anything(), { password: "pw", passphrase: null });
      await answerTest(11);
      expect(status()).toContain("11 ms");

      mockApi.ssh_test.mockRejectedValueOnce(lacksPassword);
      act(() => button(t("hosts.test"))!.click());
      await flush();
      await answer(null);
      expect(status()).toBeNull();
      expect(mockApi.host_save).not.toHaveBeenCalled();
    });

    it("tests nothing while the jump host is a problem", () => {
      const back = { ...HOST, id: "h-2", name: "bastion", jump_host_id: HOST.id };
      useVaultData.setState({ hosts: [{ ...HOST, jump_host_id: back.id }, back] });
      mount();
      act(() => button(t("hosts.test"))!.click());
      expect(mockApi.ssh_test).not.toHaveBeenCalled();
      expect(document.body.textContent).toContain(t("hosts.err.jumpLoop"));
    });

    it("keeps the answer when a field the test doesn't use changed", async () => {
      mount();
      const answer = startTest();
      setInput("host-name", "renamed");
      await answer(11);
      expect(status()).toContain("11 ms");
    });
  });
});
