import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConflictField, ConflictView } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));

let conflicts: ConflictView[] = [];
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: { sync_conflicts: async () => conflicts },
}));

const { t } = await import("@/i18n");
const { CONFLICTS } = await import("@/ipc/mock/data");
const { SyncConflictsView } = await import("./SyncConflictsView");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let host: HTMLElement | null = null;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

/** The cells of each row of the only card. */
async function rowsOf(fields: ConflictField[], conflict: Partial<ConflictView> = {}) {
  conflicts = [{ ...CONFLICTS[0], ...conflict, fields }];
  await act(async () => root!.render(<SyncConflictsView onClose={() => {}} />));
  return [...host!.querySelectorAll("section > div:nth-child(2) > div")].map((row) =>
    [...row.children].map((cell) => cell.textContent),
  );
}

describe("a conflict's rows", () => {
  it("name fixed values, switches and deleted items as the settings do", async () => {
    expect(
      await rowsOf([
        { field: "auto_start", local: { kind: "flag", value: true }, remote: { kind: "flag", value: false } },
        { field: "dark_scheme", local: { kind: "choice", value: "" }, remote: { kind: "choice", value: "nord" } },
        { field: "auto_compact_limit", local: { kind: "choice", value: "200000" }, remote: null },
        { field: "jump_host", local: { kind: "text", value: "direct" }, remote: { kind: "deleted" } },
      ]),
    ).toEqual([
      [t("hosts.fwd.autoStart"), t("sync.value.true"), t("sync.value.false")],
      [`${t("settings.termColors")} · ${t("settings.termColors.forDark")}`, "Hatoba Dark", "Nord"],
      [t("aiSettings.context.limit"), "200K", t("sync.cf.none")],
      [t("sync.field.jump_host"), "direct", t("sync.state.deleted")],
    ]);
  });

  it("say that the versions differ where neither side can show it", async () => {
    const same: ConflictField["local"] = { kind: "text", value: "Office" };
    expect(
      await rowsOf([
        { field: "password", local: null, remote: null },
        { field: "proxy", local: same, remote: { ...same } },
        { field: "other", local: null, remote: null },
      ]),
    ).toEqual([
      [t("hosts.f.password"), t("sync.cf.unseen")],
      [t("sync.field.proxy"), t("sync.cf.unseen")],
      [t("sync.field.other"), t("sync.cf.unseen")],
    ]);
  });
});
