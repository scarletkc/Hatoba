import type {
  McpSecretInput,
  McpServerInput,
  McpServerState,
  McpServerStatus,
  McpServerView,
  McpToolAnnotations,
  McpToolView,
  McpTransportView,
} from "@/ipc/types";
import { formatCommandLine } from "@/lib/commandLine";
import { parseBaseUrl, type KeyDraft } from "./aiLogic";

/** A saved value never reaches the page (`saved`), so the row keeps it or replaces it, like an API key. */
export interface SecretRow {
  uid: number;
  key: string;
  saved: boolean;
  draft: KeyDraft;
  placeholder?: string;
  /** Left without a value, the row is dropped like a blank one. Renaming the row clears it. */
  optional?: boolean;
}

let nextUid = 1;
export const newUid = (): number => nextUid++;

export const newSecretRow = (): SecretRow => ({
  uid: newUid(),
  key: "",
  saved: false,
  draft: { mode: "replace", value: "" },
});

export const savedSecretRows = (keys: readonly string[]): SecretRow[] =>
  keys.map((key) => ({ uid: newUid(), key, saved: true, draft: { mode: "keep", value: "" } }));

export type SecretKind = "env" | "header";

export interface SecretRowProblem {
  key?: "empty" | "invalid" | "duplicate";
  value?: "missing";
}

export const isBlankRow = (row: SecretRow): boolean =>
  !row.saved && row.draft.value.trim() === "" && (row.key.trim() === "" || !!row.optional);

/**
 * The user pastes only the token. A value with its own scheme, and a saved value that is kept, stay as
 * they are.
 */
export function withBearer(inputs: readonly McpSecretInput[]): McpSecretInput[] {
  return inputs.map((i) =>
    i.key.toLowerCase() === "authorization" && i.value && !/\s/.test(i.value)
      ? { ...i, value: `Bearer ${i.value}` }
      : i,
  );
}

// A name has no `=`, no whitespace, and no control character; a header name is an HTTP token (RFC 9110).
const ENV_NAME = /^[^=\s\u0000-\u001f\u007f]+$/;
const HEADER_NAME = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;

export function validateSecretRows(rows: readonly SecretRow[], kind: SecretKind): (SecretRowProblem | null)[] {
  const seen = new Set<string>();
  return rows.map((row) => {
    if (isBlankRow(row)) return null;
    const problem: SecretRowProblem = {};
    const key = row.key.trim();
    if (key === "") problem.key = "empty";
    else if (!(kind === "env" ? ENV_NAME : HEADER_NAME).test(key)) problem.key = "invalid";
    else if (seen.has(key.toLowerCase())) problem.key = "duplicate";
    seen.add(key.toLowerCase());
    if (!row.saved && row.draft.value.trim() === "") problem.value = "missing";
    return Object.keys(problem).length ? problem : null;
  });
}

/**
 * An empty name or value is a problem only once the user tried to save, so a template's empty token is
 * not an error before it is typed.
 */
export function shownRowProblems(
  problems: readonly (SecretRowProblem | null)[],
  submitted: boolean,
): (SecretRowProblem | null)[] {
  if (submitted) return [...problems];
  return problems.map((p) => (p?.key && p.key !== "empty" ? { key: p.key } : null));
}

/**
 * A saved value that is kept or replaced with nothing is `null`, which keeps the saved value for that
 * name; a row that is gone drops its value.
 */
export function secretInputs(rows: readonly SecretRow[]): McpSecretInput[] {
  return rows
    .filter((row) => !isBlankRow(row))
    .map((row): McpSecretInput => {
      const typed = row.draft.value.trim();
      const replaced = row.draft.mode === "replace" && typed !== "";
      return { key: row.key.trim(), value: !row.saved || replaced ? typed : null };
    });
}

export interface ArgRow {
  uid: number;
  value: string;
}

export type TransportKind = "stdio" | "http";

export interface McpForm {
  name: string;
  kind: TransportKind;
  command: string;
  args: ArgRow[];
  env: SecretRow[];
  url: string;
  headers: SecretRow[];
  alwaysAsk: boolean;
}

export const argRows = (values: readonly string[]): ArgRow[] => values.map((value) => ({ uid: newUid(), value }));

export function initialMcpForm(server: McpServerView | null): McpForm {
  const t = server?.transport;
  return {
    name: server?.name ?? "",
    kind: t?.kind ?? "stdio",
    command: t?.kind === "stdio" ? t.command : "",
    args: t?.kind === "stdio" ? argRows(t.args) : [],
    env: t?.kind === "stdio" ? savedSecretRows(t.env_keys) : [],
    url: t?.kind === "http" ? t.url : "",
    headers: t?.kind === "http" ? savedSecretRows(t.header_keys) : [],
    alwaysAsk: server?.always_ask ?? false,
  };
}

export interface McpFormProblems {
  name: "empty" | "taken" | null;
  command: "empty" | null;
  url: "empty" | "invalid" | null;
  secrets: (SecretRowProblem | null)[];
}

export function validateMcpForm(form: McpForm, otherNames: readonly string[] = []): McpFormProblems {
  const name = form.name.trim();
  const url = form.url.trim();
  return {
    name:
      name === "" ? "empty" : otherNames.some((n) => n.trim().toLowerCase() === name.toLowerCase()) ? "taken" : null,
    command: form.kind === "stdio" && form.command.trim() === "" ? "empty" : null,
    url: form.kind === "http" ? (url === "" ? "empty" : parseBaseUrl(url) ? null : "invalid") : null,
    secrets: validateSecretRows(
      form.kind === "stdio" ? form.env : form.headers,
      form.kind === "stdio" ? "env" : "header",
    ),
  };
}

export function freeServerName(name: string, otherNames: readonly string[]): string {
  const taken = new Set(otherNames.map((n) => n.trim().toLowerCase()));
  let candidate = name;
  for (let n = 2; taken.has(candidate.toLowerCase()); n++) candidate = `${name}-${n}`;
  return candidate;
}

export function hasMcpProblems(p: McpFormProblems): boolean {
  return !!p.name || !!p.command || !!p.url || p.secrets.some(Boolean);
}

export function mcpFormToInput(id: string | null, form: McpForm): McpServerInput {
  return {
    id,
    name: form.name.trim(),
    transport:
      form.kind === "stdio"
        ? {
            kind: "stdio",
            command: form.command.trim(),
            args: form.args.map((a) => a.value).filter((v) => v !== ""),
            env: secretInputs(form.env),
          }
        : { kind: "http", url: form.url.trim(), headers: withBearer(secretInputs(form.headers)) },
    always_ask: form.alwaysAsk,
  };
}

export function transportSummary(t: McpTransportView): string {
  return t.kind === "stdio" ? formatCommandLine(t.command, t.args) : t.url;
}

export const serverState = (status: McpServerStatus | undefined): McpServerState => status?.state ?? "stopped";

export const toolAllowed = (server: McpServerView, tool: McpToolView): boolean =>
  server.always_allow || server.always_allow_tools.includes(tool.tool);

export function withAlwaysAllow(server: McpServerView, tool: string | null, allow: boolean): McpServerView {
  if (tool === null) return { ...server, always_allow: allow };
  const rest = server.always_allow_tools.filter((x) => x !== tool);
  return { ...server, always_allow_tools: allow ? [...rest, tool] : rest };
}

export type AnnotationKey = "read_only" | "destructive" | "idempotent" | "open_world";

/** They are shown and never change whether a call asks. */
export function annotationKeys(a: McpToolAnnotations): AnnotationKey[] {
  const keys: AnnotationKey[] = [];
  if (a.read_only_hint) keys.push("read_only");
  if (a.destructive_hint) keys.push("destructive");
  if (a.idempotent_hint) keys.push("idempotent");
  if (a.open_world_hint) keys.push("open_world");
  return keys;
}

export function upsertServer(list: readonly McpServerView[], server: McpServerView): McpServerView[] {
  return list.some((s) => s.id === server.id) ? list.map((s) => (s.id === server.id ? server : s)) : [...list, server];
}

export const stderrText = (lines: readonly string[]): string => lines.join("\n").replace(/\s+$/, "");
