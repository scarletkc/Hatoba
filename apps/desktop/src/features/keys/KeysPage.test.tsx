import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

const { t } = await import("@/i18n");
const { useVaultData } = await import("@/app/data");
const { ConfirmHost } = await import("@hatoba/ui");
const { KeysPage } = await import("./KeysPage");
const { answerSecret, usePrompts } = await import("@/session/prompts");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
beforeEach(async () => {
  await act(() => useVaultData.getState().reload());
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      <>
        <KeysPage />
        <ConfirmHost />
      </>,
    ),
  );
  unmount = () => {
    root.unmount();
    host.remove();
  };
});
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

async function until<T>(find: () => T | null | undefined): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const found = find();
    if (found) return found;
    await act(() => new Promise((r) => setTimeout(r, 10)));
  }
  throw new Error("not found in time");
}

const list = () => document.querySelector<HTMLElement>("[role=listbox]")!;
const search = () => document.querySelector<HTMLInputElement>("input")!;
const rows = () => [...list().querySelectorAll<HTMLElement>("[role=option]")];
const ids = () => rows().map((r) => r.dataset.id!);
const selected = () => rows().find((r) => r.getAttribute("aria-selected") === "true")?.dataset.id;
const menuItems = () => [...document.querySelectorAll("[role=menu] [role=menuitem]")].map((b) => b.textContent);
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label);

function press(el: Element, key: string) {
  act(() => void el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })));
}

function click(el: Element) {
  act(() => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
}

describe("KeysPage list", () => {
  it("takes the focus as one list, not row by row, and names the selected key as its active option", () => {
    expect(rows().length).toBeGreaterThan(2);
    expect(list().tabIndex).toBe(0);
    expect(rows().every((r) => !r.hasAttribute("tabindex"))).toBe(true);
    act(() => list().focus());
    press(list(), "ArrowDown");
    expect(document.getElementById(list().getAttribute("aria-activedescendant")!)).toBe(rows()[1]);
  });

  it("moves the selection with ↑/↓ from the list and from the search field", () => {
    const all = ids();
    expect(selected()).toBe(all[0]);
    act(() => list().focus());
    press(list(), "ArrowDown");
    expect(selected()).toBe(all[1]);
    act(() => search().focus());
    press(search(), "ArrowDown");
    expect(selected()).toBe(all[2]);
    press(search(), "ArrowUp");
    expect(selected()).toBe(all[1]);
  });

  it("starts a search when a letter is typed on the list", () => {
    act(() => list().focus());
    press(list(), "d");
    expect(document.activeElement).toBe(search());
  });

  it("selects a key on right-click and offers its actions", () => {
    const all = ids();
    act(() => void rows()[2].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
    expect(selected()).toBe(all[2]);
    expect(menuItems()).toEqual([
      t("btn.rename"),
      t("keys.action.deploy"),
      t("keys.detail.copyPublic"),
      t("keys.action.delete"),
    ]);
  });

  it("deletes the selected key with Delete after the question", async () => {
    const all = ids();
    act(() => list().focus());
    press(list(), "ArrowDown");
    press(list(), "Delete");
    const confirmButton = await until(() => button(t("keys.delete.confirm")));
    click(confirmButton);
    await until(() => !ids().includes(all[1]) || null);
    expect(ids()).toEqual([all[0], ...all.slice(2)]);
  });
});

describe("importing a key", () => {
  it("names the key in the vault when it is already there", async () => {
    const paste = async (name: string) => {
      click(button(t("keys.import"))!);
      const [nameField] = await until(() => {
        const found = document.querySelectorAll<HTMLInputElement>("[role=dialog] input");
        return found.length > 0 ? found : null;
      });
      click(button(t("keys.import.paste"))!);
      const text = document.querySelector<HTMLTextAreaElement>("[role=dialog] textarea")!;
      for (const [field, value] of [
        [nameField, name],
        [text, "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIA\n-----END PRIVATE KEY-----"],
      ] as const)
        act(() => {
          Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")?.set?.call(field, value);
          field.dispatchEvent(new Event("input", { bubbles: true }));
        });
      act(() => nameField.form!.requestSubmit());
    };
    await paste("deploy");
    await until(() => !document.querySelector("[role=dialog]") || null);
    await paste("deploy again");
    const alert = await until(() => document.querySelector("[role=dialog] [role=alert]"));
    expect(alert.textContent).toBe(t("err.key_exists", { name: "deploy" }));
  });
});

describe("deploying a key", () => {
  const prompt = () => {
    const item = usePrompts.getState().items[0];
    return item?.kind === "secret" ? item : null;
  };

  const menuEntries = () => [...document.querySelectorAll("[role=menu] [role^=menuitem]")];

  it("asks for the password of a host that has none saved, and goes back to the dialog on Cancel", async () => {
    const host = useVaultData.getState().hosts.find((h) => h.auth_kind === "ask")!;
    click(rows().find((r) => r.dataset.id === "k-deploy")!);
    click(await until(() => button(t("keys.action.deploy"))));
    click(await until(() => document.querySelector(`[role=alertdialog] [aria-label="${t("keys.deploy.host")}"]`)));
    click(await until(() => menuEntries().find((o) => o.textContent?.includes(host.name))));

    const start = () => click(button(t("keys.deploy.action"))!);
    start();
    const asked = await until(prompt);
    expect(asked.request).toMatchObject({ kind: "password", hostName: host.name });
    await act(async () => answerSecret(asked, null));
    await until(() => !button(t("keys.deploy.action"))!.disabled || null);
    expect(document.querySelector("[role=alertdialog] [role=alert]")).toBeNull();

    start();
    const again = await until(prompt);
    // The mock, like Rust, refuses this host without the password.
    await act(async () => answerSecret(again, "pw"));
    await until(() => !document.querySelector("[role=alertdialog]") || null);
  });
});

describe("the hosts that use a key", () => {
  const dots = () => {
    const names = useVaultData.getState().hosts.filter((h) => h.key_id === "k-deploy");
    return Object.fromEntries(
      names.map(({ id, name }) => {
        const row = document.querySelector(`button[aria-label="${t("keys.detail.editHost", { name })}"]`);
        return [id, row?.querySelector<HTMLElement>("[style]")?.style.background];
      }),
    );
  };

  it("show in the colours of the Hosts page, an offline host in grey, and keep them between visits", async () => {
    click(rows().find((r) => r.dataset.id === "k-deploy")!);
    await until(() => Object.values(dots()).includes("var(--green)") || null);
    const colours = dots();
    expect(colours["h-staging-web"]).toBe("var(--fg3)");

    click(rows().find((r) => r.dataset.id === "k-bastion")!);
    click(rows().find((r) => r.dataset.id === "k-deploy")!);
    expect(dots()).toEqual(colours);
  });
});

describe("KeysPage known hosts", () => {
  async function showKnownHosts() {
    const radio = [...document.querySelectorAll<HTMLButtonElement>("[role=radio]")].find(
      (r) => r.textContent === t("keys.view.knownHosts"),
    )!;
    click(radio);
    await until(() => document.querySelector(`[role=listbox][aria-label="${t("keys.known.list")}"]`));
  }
  const knownIds = () => rows().map((r) => r.dataset.id!);

  it("keeps the switch, and keyboard focus on it, when it changes the view", async () => {
    const radio = [...document.querySelectorAll<HTMLButtonElement>("[role=radio]")].find(
      (r) => r.textContent === t("keys.view.knownHosts"),
    )!;
    act(() => radio.focus());
    await showKnownHosts();
    // A new switch would place its pill without sliding it.
    expect(radio.isConnected).toBe(true);
    expect(document.activeElement).toMatchObject({ textContent: t("keys.view.knownHosts") });
    expect(document.activeElement?.getAttribute("aria-checked")).toBe("true");
  });

  it("lists each server once, in address order, and finds it by the saved host that connects there", async () => {
    await showKnownHosts();
    const ids = knownIds();
    // 43.206.118.27:22 has two trusted key types.
    expect(ids.filter((id) => id === "43.206.118.27:22")).toHaveLength(1);
    expect(ids.indexOf("10.0.8.21:22")).toBeLessThan(ids.indexOf("43.206.118.27:22"));
    expect(ids.indexOf("43.206.118.27:22")).toBeLessThan(ids.indexOf("172.31.40.8:22"));
    act(() => {
      const input = search();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "prod-api-tokyo-02");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(rows().map((r) => r.textContent)).toEqual([expect.stringContaining("43.206.118.31:22")]);
  });

  it("removes the selected host key with Delete, without a question", async () => {
    await showKnownHosts();
    const all = knownIds();
    act(() => list().focus());
    press(list(), "Delete");
    await until(() => !knownIds().includes(all[0]) || null);
    expect(knownIds()).toEqual(all.slice(1));
    expect(document.querySelector("[role=alertdialog]")).toBeNull();
  });

  it("keeps keyboard focus on the list after Remove in the detail", async () => {
    await showKnownHosts();
    const all = knownIds();
    const remove = [...document.querySelectorAll<HTMLButtonElement>("aside button")].find(
      (b) => b.textContent === t("keys.known.remove"),
    )!;
    act(() => remove.focus());
    click(remove);
    await until(() => !knownIds().includes(all[0]) || null);
    expect(document.activeElement).toBe(list());
  });

  it("removes one host key for a held Delete", async () => {
    await showKnownHosts();
    const all = knownIds();
    act(() => list().focus());
    press(list(), "Delete");
    await until(() => !knownIds().includes(all[0]) || null);
    // The key's auto-repeat, after the first removal selected the next row.
    act(
      () =>
        void list().dispatchEvent(
          new KeyboardEvent("keydown", { key: "Delete", repeat: true, bubbles: true, cancelable: true }),
        ),
    );
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(knownIds()).toEqual(all.slice(1));
  });

  it("imports the new host keys of a known_hosts file, and never one already trusted", async () => {
    await showKnownHosts();
    const before = knownIds();
    click(button(t("keys.import"))!);
    const boxes = await until(() => {
      const found = [...document.querySelectorAll<HTMLButtonElement>("[role=group] [role=checkbox]")];
      return found.length > 0 ? found : null;
    });
    const ticked = boxes.filter((b) => b.getAttribute("aria-checked") === "true");
    // Several keys of one server share a label, so each box is described by its fingerprint.
    const described = (b: HTMLElement) =>
      b
        .getAttribute("aria-describedby")!
        .split(" ")
        .map((id) => document.getElementById(id)?.textContent ?? "")
        .join(" ");
    expect(boxes.every((b) => described(b).includes("SHA256:"))).toBe(true);
    // The file's copy of a trusted key, and its other key for a host that trusts one already.
    expect(boxes.filter((b) => b.disabled).length).toBeGreaterThan(0);
    expect(ticked.every((b) => !b.disabled)).toBe(true);
    // A row is a server, and several of the file's keys can belong to one.
    const servers = new Set(ticked.map((b) => b.querySelector("[title]")!.getAttribute("title")!.toLowerCase()));
    const added = [...servers].filter((id) => !before.includes(id));
    expect(added.length).toBeGreaterThan(0);
    click(button(t("keys.known.import.submit", { n: ticked.length }))!);
    await until(() => knownIds().length === before.length + added.length || null);
    expect(knownIds()).toEqual(expect.arrayContaining(added));
  });
});
