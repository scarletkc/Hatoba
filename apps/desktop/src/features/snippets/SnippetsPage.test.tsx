import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
// jsdom has no scrollIntoView, which the keyboard selection calls.
Element.prototype.scrollIntoView = vi.fn();

const { t } = await import("@/i18n");
const { useVaultData } = await import("@/app/data");
const { ConfirmHost } = await import("@hatoba/ui");
const { SnippetsPage } = await import("./SnippetsPage");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: () => void;
beforeEach(async () => {
  await act(() => useVaultData.getState().reload());
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  act(() =>
    root.render(
      <>
        <SnippetsPage />
        <ConfirmHost />
      </>,
    ),
  );
  unmount = () => {
    act(() => root.unmount());
    host.remove();
  };
});
afterEach(() => unmount());

async function until(check: () => void) {
  await vi.waitFor(async () => {
    // React renders when an act ends.
    await act(async () => {});
    check();
  });
}
const list = () => document.querySelector<HTMLElement>("[role=listbox]")!;
const rows = () => [...list().querySelectorAll<HTMLElement>("[role=option]")];
const form = () => document.querySelector<HTMLFormElement>("form");
const field = (label: string) =>
  document.getElementById([...document.querySelectorAll("label")].find((l) => l.textContent === label)!.htmlFor) as
    HTMLInputElement | HTMLTextAreaElement;
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!;

function fill(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function press(el: Element, key: string) {
  act(() => void el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })));
}

describe("SnippetsPage", () => {
  it("finds a snippet by its tag", () => {
    const all = useVaultData.getState().snippets;
    const tagged = all.filter((x) => x.tags.includes("nginx"));
    expect(rows()).toHaveLength(all.length);
    expect(tagged.length).toBeGreaterThan(0);
    expect(tagged.length).toBeLessThan(all.length);
    fill(document.querySelector<HTMLInputElement>("input")!, "nginx");
    expect(rows().map((r) => r.dataset.id)).toEqual(tagged.map((x) => x.id));
  });

  it("adds a snippet once it has a name and a command, and selects it", async () => {
    act(() => button(t("snippets.add")).click());
    act(() => form()!.requestSubmit());
    expect(form()!.textContent).toContain(t("snippets.err.name"));
    expect(form()!.textContent).toContain(t("snippets.err.command"));

    fill(field(t("snippets.f.name")), "Uptime");
    fill(field(t("snippets.f.command")), "uptime");
    act(() => form()!.requestSubmit());
    await until(() => {
      const saved = useVaultData.getState().snippets.find((x) => x.name === "Uptime");
      expect(saved?.command).toBe("uptime");
      expect(rows().find((r) => r.getAttribute("aria-selected") === "true")?.dataset.id).toBe(saved!.id);
    });
  });

  it("edits the selected snippet with Enter and deletes it with Delete after asking", async () => {
    const [first] = useVaultData.getState().snippets;
    act(() => list().focus());
    expect(rows().some((r) => r.getAttribute("aria-selected") === "true")).toBe(false);
    press(list(), "ArrowDown");
    press(list(), "Enter");
    expect(field(t("snippets.f.command")).value).toBe(first.command);
    act(() => button(t("btn.cancel")).click());
    await until(() => expect(form()).toBeNull());

    press(list(), "Delete");
    await until(() => expect(document.body.textContent).toContain(t("snippets.delete.title", { name: first.name })));
    act(() => button(t("btn.delete")).click());
    await until(() => expect(useVaultData.getState().snippets.map((x) => x.id)).not.toContain(first.id));
  });
});
