import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ImportCandidate, ImportProblem } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { t, LOCALES, getLocale, setLocale } = await import("@/i18n");
const { api } = await import("@/ipc/api");
const { ImportDialog } = await import("./ImportDialog");
const { ImportWarnings } = await import("./ImportWarnings");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

function render(ui: React.ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

async function until<T>(find: () => T | null | undefined): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

const dialogText = () => document.querySelector("[role=dialog]")?.textContent ?? "";
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);

describe("ImportDialog", () => {
  it("lists another client's sessions with their folders and what stays behind", async () => {
    render(<ImportDialog source="xshell" onClose={() => {}} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    const text = dialogText();
    expect(text).toContain(t("hosts.import.titleFrom", { app: "Xshell" }));
    expect(text).toContain("mysql-master");
    expect(text).toContain(" / DB");
    expect(text).toContain(t("hosts.import.keyKept", { app: "Xshell" }));
    expect(text).toContain(t("hosts.import.proxySkipped"));
    expect(text).toContain(t("hosts.import.passwordsNote"));
    expect(button(t("hosts.import.submit", { n: 4 }))).toBeDefined();
  });

  it("reads the sessions again from a file the user chooses", async () => {
    render(<ImportDialog source="xshell" onClose={() => {}} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    expect(dialogText()).not.toContain("/demo/export.xts");
    await act(async () => button(t("hosts.import.chooseFile"))?.click());
    expect(button(t("hosts.import.submit", { n: 0 }))?.disabled).toBe(true);
    await until(() => dialogText().includes(t("hosts.import.subtitle", { path: "/demo/export.xts" })) || null);
  });

  it("reads SecureCRT's sessions from an export or a configuration folder the user chooses", async () => {
    render(<ImportDialog source="securecrt" onClose={() => {}} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    expect(dialogText()).toContain("core-sw1");
    expect(dialogText()).toContain("HQ / Core");
    await act(async () => button(t("hosts.import.chooseFile"))?.click());
    await until(() => dialogText().includes(t("hosts.import.subtitle", { path: "/demo/export.xml" })) || null);
    await act(async () => button(t("hosts.import.chooseFolder"))?.click());
    await until(() => dialogText().includes(t("hosts.import.subtitle", { path: "/demo/folder" })) || null);
  });

  it("imports the ticked hosts into groups named after their folders, then closes", async () => {
    const onClose = vi.fn();
    render(<ImportDialog source="tabby" onClose={onClose} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    await act(async () => button(t("hosts.import.submit", { n: 3 }))?.click());
    await until(() => onClose.mock.calls.length > 0 || null);
    const hosts = await api.hosts_list();
    const api01 = hosts.find((h) => h.name === "api");
    const groups = await api.groups_list();
    expect(groups.find((g) => g.id === api01?.group_id)?.name).toBe("Work / API");
  });

  it("stays open after an import that left something out, and lists it by host", async () => {
    const onClose = vi.fn();
    render(<ImportDialog source="ssh_config" onClose={onClose} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    const keys = [...document.querySelectorAll<HTMLElement>("[role=dialog] [role=checkbox]")].at(-1);
    await act(async () => keys?.click());
    const submit = [...document.querySelectorAll<HTMLButtonElement>("button")].at(-1);
    await act(async () => submit?.click());
    const done = await until(() => button(t("btn.done")));
    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(done);
    const items = [...document.querySelectorAll("[role=dialog] ul ul")].map((ul) => ul.parentElement?.textContent);
    expect(items).toEqual([
      "build-arm" + "ci@10.0.4.31:22" + t("hosts.import.problem.key_passphrase", { path: "~/.ssh/build_ed25519" }),
      "lab-gpu" +
        "kc@gpu.lab.internal:22" +
        t("hosts.import.problem.proxy_skipped", { proxy: "ProxyCommand nc -X 5 -x 127.0.0.1:7890 %h %p" }),
    ]);
    act(() => done.click());
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("names ~/.ssh/config and has nothing to choose for it", async () => {
    render(<ImportDialog source="ssh_config" onClose={() => {}} />);
    await until(() => document.querySelector("[role=dialog] [role=group]"));
    expect(dialogText()).toContain(t("hosts.import.title"));
    expect(dialogText()).toContain(t("hosts.import.proxyCommand"));
    expect(dialogText()).not.toContain(t("hosts.import.passwordsNote"));
    expect(button(t("hosts.import.chooseFile"))).toBeUndefined();
    expect(button(t("hosts.import.chooseFolder"))).toBeUndefined();
  });
});

describe("ImportWarnings", () => {
  const candidate = (id: string, more: Partial<ImportCandidate> = {}): ImportCandidate => ({
    id,
    name: id,
    address: `${id}.example.org`,
    port: 22,
    username: "ops",
    folder: null,
    identity_file: null,
    identity_file_found: false,
    kept_key: null,
    jump: null,
    proxy: null,
    skipped_proxy: null,
    exists: false,
    ...more,
  });

  it("tells apart two sessions with the same name", () => {
    const db = (folder: string, address: string) => candidate(`${folder}/db`, { name: "db", folder, address });
    render(
      <ImportWarnings
        warnings={[{ id: "Prod/db", problems: [{ kind: "note_too_long" }] }]}
        candidates={[db("Staging", "10.0.1.5"), db("Prod", "10.0.0.5")]}
        app="SecureCRT"
      />,
    );
    const items = [...document.querySelectorAll("ul ul")].map((ul) => ul.parentElement?.textContent);
    expect(items).toEqual(["db" + "ops@10.0.0.5:22" + "Prod" + t("hosts.import.problem.note_too_long")]);
  });

  const path = "C:\\keys\\id";
  const problems: ImportProblem[] = [
    { kind: "key_unlisted", path },
    { kind: "key_unreadable", path },
    { kind: "key_passphrase", path },
    { kind: "key_on_security_key", path },
    { kind: "key_rejected", path, reason: "unsupported_format" },
    { kind: "key_kept", key: "id_rsa" },
    { kind: "key_kept", key: "" },
    { kind: "proxy_skipped", proxy: "SOCKS4 proxy 10.0.0.1:1080" },
    ...(["address", "username", "username_colon", "too_long"] as const).map((reason) => ({
      kind: "proxy_rejected" as const,
      proxy: "HTTP proxy.example.org:3128",
      reason,
    })),
    { kind: "jump_missing", jump: "bastion" },
    ...(["name", "name_too_long", "value", "value_too_long", "too_many", "too_large"] as const).map((reason) => ({
      kind: "env_rejected" as const,
      name: "LANG",
      reason,
    })),
    { kind: "note_too_long" },
    { kind: "host_too_large" },
  ];

  it.each(LOCALES)("says every problem in full in %s", (locale) => {
    const before = getLocale();
    setLocale(locale);
    try {
      render(<ImportWarnings warnings={[{ id: "web", problems }]} candidates={[candidate("web")]} app="Xshell" />);
      const texts = [...document.querySelectorAll("ul ul li")].map((li) => li.textContent ?? "");
      expect(texts).toHaveLength(problems.length);
      expect(new Set(texts).size).toBe(problems.length);
      expect(texts.filter((text) => !text || /[{}]|hosts\.|key\.err|settings\./.test(text))).toEqual([]);
    } finally {
      act(() => setLocale(before));
    }
  });
});
