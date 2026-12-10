/**
 * Checked like Rust. `?memory=demo` starts with sample memories; `?memory=full` with global
 * memories that leave no room.
 */

import {
  cleanMemoryContent,
  cleanMemoryName,
  editedIds,
  MEMORY_CONTENT_MAX_BYTES,
  MEMORY_DESCRIPTION_MAX_CHARS,
  MEMORY_MAX_BYTES,
  MEMORY_NAME_MAX_CHARS,
  memoryProblem,
  memoryScope,
  scopeFields,
  type MemoryScope,
} from "@/lib/ai/memory";
import { appError, type HatobaApi } from "../api";
import type { AiMemoryView, AppError } from "../types";

export type AiMemoryApi = Pick<
  HatobaApi,
  "ai_memories_list" | "ai_memory_save" | "ai_memory_delete" | "ai_memories_delete_all"
>;

const DETAIL = {
  empty_name: "The memory has no name.",
  long_name: `The name is longer than ${MEMORY_NAME_MAX_CHARS} characters.`,
  long_description: `The description is longer than ${MEMORY_DESCRIPTION_MAX_CHARS} characters.`,
  empty_content: "The memory is empty. To remove a memory, delete it.",
  long_content: `The memory is longer than ${MEMORY_CONTENT_MAX_BYTES} bytes.`,
  taken: "Another memory has this name.",
  full: "Memory is full.",
} as const;

function demoMemories(): AiMemoryView[] {
  const now = Date.now();
  const global = scopeFields("global");
  return [
    {
      id: "mem-1",
      name: "sudo",
      description: null,
      content: "Uses doas, not sudo.",
      ...scopeFields("host:h-staging-web"),
      updated_at: now - 5 * 86_400_000,
    },
    {
      id: "mem-2",
      name: "Deploys",
      description: "How the API is deployed: paths, release steps, process manager",
      content: [
        "The API lives in /srv/api, a checkout of main.",
        "",
        "Release: `git pull`, then `make deploy`, which builds and restarts it with pm2 (not systemd).",
        "Logs: `pm2 logs api`. Config: /srv/api/.env, which is not in git.",
        "Roll back with `git checkout <tag> && make deploy`.",
      ].join("\n"),
      ...scopeFields("host:h-api-tokyo"),
      updated_at: now - 2 * 86_400_000,
    },
    {
      id: "mem-3",
      name: "Replies",
      description: null,
      content: "Answer in Chinese; keep commands and file paths in English.",
      ...global,
      updated_at: now - 3_600_000,
    },
    {
      id: "mem-4",
      name: "Shell",
      description: null,
      content: "PowerShell 7 is the default; Windows PowerShell 5.1 is also installed.",
      ...scopeFields("local:DEMO-PC"),
      updated_at: now - 86_400_000,
    },
  ];
}

export interface MemoryPlace {
  scope: MemoryScope;
  name: string;
}

export interface MemoryToolArgs {
  action: string;
  scope: string;
  name: string;
  description: string;
  content: string;
  old_string: string | null;
  new_string: string | null;
}

export interface AiMemoryMock extends AiMemoryApi {
  memory_tool(args: MemoryToolArgs, place: MemoryPlace | null): { status: "ok" | "error"; content: string };
}

/** As Rust's `memory::changed`: the description and the content an edit saves, or why it can't. */
function changed(
  kept: AiMemoryView[],
  { description, old_string: old, new_string: replacement }: MemoryToolArgs,
  memory: string,
): { description: string; content: string } | { error: string } {
  const given = cleanMemoryName(description);
  const content = kept.map((m) => m.content).join("\n\n");
  const keep = given || (kept.find((m) => m.description)?.description ?? "");
  const unused = (old === null && replacement === null) || (old === "" && replacement === "");
  if (given && unused) return { description: given, content };
  if (old === null && replacement === null)
    return { error: "The arguments are not valid: edit needs a description, or old_string and new_string." };
  if (old === null || replacement === null)
    return { error: "The arguments are not valid: an edit of the content needs both old_string and new_string." };
  if (!old) return { error: "The text to replace is empty. To replace the whole memory, save it again." };
  const lf = (text: string) => text.replace(/\r\n?/g, "\n");
  const count = content.split(lf(old)).length - 1;
  if (count === 0)
    return {
      error: `The text to replace was not found in ${memory}, so nothing was changed. It must match the memory exactly, including spaces, tabs and line breaks: read the memory and copy the text from the result.`,
    };
  if (count > 1)
    return {
      error: `The text to replace appears ${count} times in ${memory}, so nothing was changed. Include more of the text around it to make it unique.`,
    };
  return { description: keep, content: content.replace(lf(old), () => lf(replacement)) };
}

export function createAiMemoryMock(): AiMemoryMock {
  const flags = new Set((new URLSearchParams(location.search).get("memory") ?? "").split(",").map((x) => x.trim()));
  let memories: AiMemoryView[] = flags.has("demo") ? demoMemories() : [];
  if (flags.has("full"))
    memories = [
      {
        id: "mem-big",
        name: "Runbook",
        description: null,
        content: "x".repeat(MEMORY_MAX_BYTES - 7),
        ...scopeFields("global"),
        updated_at: Date.now(),
      },
    ];
  let seq = 0;

  function save(
    replaced: readonly string[],
    scope: MemoryScope,
    name: string,
    description: string,
    content: string,
  ): AiMemoryView {
    const problem = memoryProblem(memories, replaced, scope, name, description, content);
    if (problem) throw appError("invalid_input", DETAIL[problem], { field: "memory" });
    const id = replaced[0] ?? `mem-new-${++seq}`;
    const saved: AiMemoryView = {
      id,
      name: cleanMemoryName(name),
      description: cleanMemoryName(description) || null,
      content: cleanMemoryContent(content),
      ...scopeFields(scope),
      updated_at: Date.now(),
    };
    memories = replaced.length
      ? memories.flatMap((m) => (m.id === id ? [saved] : replaced.includes(m.id) ? [] : [m]))
      : [...memories, saved];
    return structuredClone(saved);
  }

  const named = (scope: MemoryScope, name: string) =>
    memories.filter((m) => memoryScope(m) === scope && m.name === name).map((m) => m.id);

  return {
    ai_memories_list: async () => structuredClone(memories),
    ai_memory_save: async (input) => {
      if (input.id && !memories.some((m) => m.id === input.id)) throw appError("not_found", "memory not found");
      const scope = memoryScope(input);
      const replaced = editedIds(memories, input.id, scope, input.name);
      return save(replaced, scope, input.name, input.description ?? "", input.content);
    },
    ai_memory_delete: async (id) => {
      if (!memories.some((m) => m.id === id)) throw appError("not_found", "memory not found");
      memories = memories.filter((m) => m.id !== id);
    },
    ai_memories_delete_all: async () => {
      memories = [];
    },
    memory_tool: (args, place) => {
      const { action, scope, name, description, content } = args;
      // As Rust's `memory::run`: memories saved under one name before a sync count as one.
      if (scope !== "global" && scope !== "host")
        return { status: "error", content: "The arguments are not valid: scope must be global or host." };
      if (scope === "host" && !place)
        return {
          status: "error",
          content: "This conversation is not on a saved host or a local terminal, so it has no host memories.",
        };
      const at = scope === "host" ? place : null;
      const [kind, of] = at ? ["host memory", ` of ${at.name}`] : ["global memory", ""];
      const clean = cleanMemoryName(name);
      const found = named(at?.scope ?? "global", clean);
      if (action !== "save" && !found.length)
        return { status: "error", content: `There is no ${kind} named "${clean}"${of}.` };
      if (action === "read")
        return {
          status: "ok",
          content: memories
            .filter((m) => found.includes(m.id))
            .map((m) => m.content)
            .join("\n\n"),
        };
      if (action === "delete") {
        memories = memories.filter((m) => !found.includes(m.id));
        return { status: "ok", content: `Deleted the ${kind} "${clean}"${of}.` };
      }
      try {
        if (action === "edit") {
          const kept = memories.filter((m) => found.includes(m.id));
          const edit = changed(kept, args, `the ${kind} "${clean}"${of}`);
          if ("error" in edit) return { status: "error", content: edit.error };
          save(found, at?.scope ?? "global", clean, edit.description, edit.content);
          return { status: "ok", content: `Edited the ${kind} "${clean}"${of}.` };
        }
        const saved = save(found, at?.scope ?? "global", name, description, content);
        return { status: "ok", content: `Saved the ${kind} "${saved.name}"${of}.` };
      } catch (e) {
        return { status: "error", content: (e as AppError).detail };
      }
    },
  };
}
