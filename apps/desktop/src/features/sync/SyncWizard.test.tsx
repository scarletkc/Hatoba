import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appError } from "@/ipc/api";
import type { DeployPlan, DeployStart } from "@/ipc/types";

// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
const { SyncWizard } = await import("./SyncWizard");

const mocks = vi.hoisted(() => ({
  deploy_sign_in: vi.fn(),
  deploy_sign_in_again: vi.fn(),
  deploy_sign_in_cancel: vi.fn(),
  deploy_inspect: vi.fn(),
  deploy_join: vi.fn(),
  deploy_cancel: vi.fn(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: mocks,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const START: DeployStart = {
  handle: "deployment",
  account_owned: false,
  accounts: [{ id: "account", name: "Personal" }],
  worker_name: "hatoba-sync",
  database_name: "hatoba",
};
const HOLDS_VAULT: DeployPlan = {
  subdomain: "kc",
  worker: "has_vault",
  database: null,
  database_name: null,
  vault_url: "https://hatoba-sync.kc.workers.dev",
};

let root: Root | null = null;
let host: HTMLElement | null = null;
beforeEach(() => {
  Object.values(mocks).forEach((mock) => mock.mockReset());
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(<SyncWizard />));
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

const press = async (label: RegExp) =>
  act(async () => [...host!.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""))!.click());

function type(value: string) {
  const input = host!.querySelector("input")!;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("joining the vault of a Worker found with a Cloudflare sign-in", () => {
  it("goes back to the review for a new sign-in when the sign-in ended", async () => {
    mocks.deploy_sign_in.mockResolvedValue(START);
    mocks.deploy_inspect.mockResolvedValue(HOLDS_VAULT);
    mocks.deploy_join.mockRejectedValue(appError("cloudflare_signed_out", "the Cloudflare sign-in has expired"));
    mocks.deploy_sign_in_again.mockResolvedValue(undefined);

    await press(/^Continue$/);
    await press(/^Sign In to Cloudflare$/);
    await press(/^Connect$/);
    type("the master password");
    await press(/^Merge and Turn On Sync$/);

    expect(host!.textContent).toContain("The Cloudflare sign-in has expired.");
    expect(host!.querySelector("input[type=password]")).toBeNull();
    expect(mocks.deploy_inspect).toHaveBeenCalledTimes(1);

    await press(/^Sign in again$/);

    expect(mocks.deploy_sign_in_again).toHaveBeenCalledWith("deployment", expect.anything(), expect.any(Function));
    expect(mocks.deploy_inspect).toHaveBeenCalledTimes(2);
    expect(mocks.deploy_cancel).not.toHaveBeenCalled();
    await press(/^Connect$/);
    expect(host!.querySelector("input")).not.toBeNull();
  });
});
