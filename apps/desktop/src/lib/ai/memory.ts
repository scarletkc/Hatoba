/**
 * The memories the assistant keeps across conversations. Rust checks a memory the same way
 * when it is saved (`ai/memory.rs` in crates/hatoba-assistant); the limits are the
 * `MAX_MEMORY_*` constants in crates/hatoba-ai/src/tools/defs.rs.
 */

import type { AiMemoryView } from "@/ipc/types";
import { byteCount } from "../bytes";
import { charCount } from "./instructions";

export const MEMORY_MAX_BYTES = 16 * 1024;
/** For the text of a memory with a description, which doesn't count toward {@link MEMORY_MAX_BYTES}. */
export const MEMORY_CONTENT_MAX_BYTES = 16 * 1024;
export const MEMORY_NAME_MAX_CHARS = 100;
export const MEMORY_DESCRIPTION_MAX_CHARS = 200;

export type MemoryScope = "global" | `host:${string}` | `local:${string}`;

type Scoped = Pick<AiMemoryView, "host_id" | "local">;

export function memoryScope(m: Scoped): MemoryScope {
  if (m.host_id) return `host:${m.host_id}`;
  return m.local ? `local:${m.local}` : "global";
}

export function scopeFields(scope: MemoryScope): Scoped {
  if (scope.startsWith("host:")) return { host_id: scope.slice("host:".length), local: null };
  if (scope.startsWith("local:")) return { host_id: null, local: scope.slice("local:".length) };
  return { host_id: null, local: null };
}

export function cleanMemoryName(name: string): string {
  return name.replace(/\p{Cc}/gu, " ").trim();
}

export function cleanMemoryContent(content: string): string {
  return content.replace(/\r\n?/g, "\n").trim();
}

type Sized = Pick<AiMemoryView, "name" | "description" | "content">;

/** A memory with a description counts it in place of its text, as its note shows it. */
export function memorySize(memory: Sized): number {
  return byteCount(memory.name) + byteCount(memory.description || memory.content);
}

export function memoriesSize(memories: readonly Sized[]): number {
  return memories.reduce((sum, m) => sum + memorySize(m), 0);
}

export type MemoryProblem =
  "empty_name" | "long_name" | "long_description" | "empty_content" | "long_content" | "taken" | "full";

/**
 * The memories an edit of `id` (null adds one) into `scope` saves in place of, as Rust's `memory::edited`: `id`, and
 * when the edit keeps its name and its scope, the other memories of that name there, which devices saved before they
 * synced and which count as one with it.
 */
export function editedIds(
  memories: readonly AiMemoryView[],
  id: string | null,
  scope: MemoryScope,
  name: string,
): string[] {
  if (id === null) return [];
  const clean = cleanMemoryName(name);
  const edited = memories.find((m) => m.id === id);
  const kept = edited?.name === clean && memoryScope(edited) === scope;
  return [
    id,
    ...(kept
      ? memories.filter((m) => m.id !== id && m.name === clean && memoryScope(m) === scope).map((m) => m.id)
      : []),
  ];
}

export function memoryProblem(
  memories: readonly AiMemoryView[],
  replaced: readonly string[],
  scope: MemoryScope,
  name: string,
  description: string,
  content: string,
): MemoryProblem | null {
  const memory = {
    name: cleanMemoryName(name),
    description: cleanMemoryName(description),
    content: cleanMemoryContent(content),
  };
  if (!memory.name) return "empty_name";
  if (charCount(memory.name) > MEMORY_NAME_MAX_CHARS) return "long_name";
  if (charCount(memory.description) > MEMORY_DESCRIPTION_MAX_CHARS) return "long_description";
  if (!memory.content) return "empty_content";
  if (byteCount(memory.content) > MEMORY_CONTENT_MAX_BYTES) return "long_content";
  const others = memories.filter((m) => !replaced.includes(m.id) && memoryScope(m) === scope);
  if (others.some((m) => m.name === memory.name)) return "taken";
  if (memoriesSize(others) + memorySize(memory) > MEMORY_MAX_BYTES) return "full";
  return null;
}
