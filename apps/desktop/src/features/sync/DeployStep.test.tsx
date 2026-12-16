import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appError } from "@/ipc/api";
import { DeployStep } from "./DeployStep";
import { EMPTY_DEPLOY, type DeployForm } from "./wizardTypes";

const mocks = vi.hoisted(() => ({
  deploy_run: vi.fn(),
  deploy_cleanup: vi.fn(),
  deploy_sign_in_again: vi.fn(),
  deploy_sign_in_cancel: vi.fn(),
}));
vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: mocks,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const signedOut = appError("cloudflare_signed_out", "the Cloudflare sign-in has expired");

/** A signed-in deployment whose sign-in ended at the upload. */
const STOPPED: DeployForm = {
  ...EMPTY_DEPLOY,
  phase: "run",
  start: {
    handle: "deployment",
    account_owned: false,
    accounts: [{ id: "account", name: "Personal" }],
    worker_name: "hatoba-sync",
    database_name: "hatoba",
  },
  accountId: "account",
  workerName: "hatoba-sync",
  databaseName: "hatoba",
  steps: { verify: "done", inspect: "done", create_database: "done", migrate: "done", upload: "failed" },
  run: "failed",
  runError: signedOut,
};

function Wizard() {
  const [form, set] = useState(STOPPED);
  return <DeployStep form={form} set={set} onBack={() => {}} onReady={() => {}} onJoin={() => {}} />;
}

let root: Root | null = null;
let host: HTMLElement | null = null;
beforeEach(() => {
  Object.values(mocks).forEach((mock) => mock.mockReset());
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(<Wizard />));
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

const press = async (label: RegExp) =>
  act(async () => [...host!.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""))!.click());

describe("a deployment whose Cloudflare sign-in ended", () => {
  it("continues a removal, not the deployment, after a new sign-in", async () => {
    mocks.deploy_cleanup.mockRejectedValueOnce(signedOut).mockResolvedValueOnce(undefined);
    mocks.deploy_sign_in_again.mockResolvedValue(undefined);

    await press(/^Remove what Hatoba created$/);
    expect(host!.textContent).toContain("The Cloudflare sign-in has expired.");
    await press(/^Sign in again$/);

    expect(mocks.deploy_cleanup).toHaveBeenCalledTimes(2);
    expect(mocks.deploy_run).not.toHaveBeenCalled();
    expect(host!.textContent).toContain("Removed the Worker and database this deployment created.");
  });

  it("continues the deployment after a new sign-in", async () => {
    mocks.deploy_sign_in_again.mockResolvedValue(undefined);
    mocks.deploy_run.mockResolvedValue({ url: "https://hatoba-sync.kc.workers.dev", ready: true });

    await press(/^Sign in again$/);

    expect(mocks.deploy_run).toHaveBeenCalledTimes(1);
    expect(mocks.deploy_cleanup).not.toHaveBeenCalled();
  });

  it("says next to the link why a new sign-in did not finish", async () => {
    mocks.deploy_sign_in_again.mockRejectedValue(appError("cloudflare_sign_in", "the sign-in did not finish"));

    await press(/^Sign in again$/);

    expect(host!.textContent).toContain("The Cloudflare sign-in didn’t finish. Try again.");
    expect(mocks.deploy_run).not.toHaveBeenCalled();
    // A cancelled one leaves nothing behind.
    mocks.deploy_sign_in_again.mockRejectedValue(appError("cancelled", "the sign-in was cancelled"));
    await press(/^Sign in again$/);
    expect(host!.textContent).not.toContain("didn’t finish");
  });
});
