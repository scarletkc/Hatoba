import type { AppError, D1Database, DeployPlan, DeployStart, DeployStep, SyncTestResult } from "@/ipc/types";

export type Method = "deploy" | "worker" | "server" | "d1";

export type Probe =
  | { status: "idle" }
  | { status: "testing" }
  | { status: "ok"; result: SyncTestResult }
  | { status: "failed"; message: string; offline?: boolean };

export interface WorkerForm {
  url: string;
  token: string;
  /** The Worker or server refused the token when the setup finished. */
  tokenRejected: boolean;
  test: Probe;
}

export interface D1Form {
  accountId: string;
  apiToken: string;
  databaseId: string;
  databases: D1Database[];
  verify: Probe;
  initialized: boolean;
  checking: boolean;
}

export const EMPTY_WORKER: WorkerForm = {
  url: "",
  token: "",
  tokenRejected: false,
  test: { status: "idle" },
};
export const EMPTY_D1: D1Form = {
  accountId: "",
  apiToken: "",
  databaseId: "",
  databases: [],
  verify: { status: "idle" },
  initialized: false,
  checking: false,
};

/** Kept by the wizard so going back and forth keeps its progress. */
export interface DeployForm {
  phase: "start" | "review" | "run";
  /** The start asks for an API token instead of a sign-in to Cloudflare. */
  useToken: boolean;
  /** Cleared as soon as Rust accepts it. */
  apiToken: string;
  accountId: string;
  start: DeployStart | null;
  verifying: boolean;
  startError: AppError | null;
  workerName: string;
  databaseName: string;
  subdomain: string;
  namesOpen: boolean;
  plan: DeployPlan | null;
  inspecting: boolean;
  planError: AppError | null;
  steps: Partial<Record<DeployStep, StepState>>;
  run: "idle" | "running" | "failed" | "waiting" | "ready" | "removing" | "removed";
  runError: AppError | null;
  url: string | null;
}

export type StepState = "running" | "done" | "skipped" | "failed";

export const DEPLOY_STEPS: DeployStep[] = [
  "verify",
  "inspect",
  "create_database",
  "migrate",
  "upload",
  "setup_token",
  "route",
  "wait",
];

export const EMPTY_DEPLOY: DeployForm = {
  phase: "start",
  useToken: false,
  apiToken: "",
  accountId: "",
  start: null,
  verifying: false,
  startError: null,
  workerName: "",
  databaseName: "",
  subdomain: "",
  namesOpen: false,
  plan: null,
  inspecting: false,
  planError: null,
  steps: {},
  run: "idle",
  runError: null,
  url: null,
};

export function normalizeWorkerUrl(raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!trimmed) return "";
  return /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
}
