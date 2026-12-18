import type { HatobaApi } from "../api";
import type { SnippetView } from "../types";
import { fail, type MockDeps } from "./shared";

export function createSnippetsMock(ctx: MockDeps): Pick<HatobaApi, "snippet_save" | "snippet_delete"> {
  const { state } = ctx;
  return {
    snippet_save: async (input) => {
      ctx.needUnlocked();
      const name = input.name.trim();
      const command = input.command.replace(/\r\n/g, "\n").replace(/^[\r\n]+|[\r\n]+$/g, "");
      if (!name) fail("invalid_input", "name is required", { field: "name" });
      if (!command.trim()) fail("invalid_input", "command is required", { field: "command" });
      if (input.id && !state.snippets.some((x) => x.id === input.id)) fail("not_found");
      const saved: SnippetView = { id: input.id ?? ctx.id("sn"), name, command, tags: [...new Set(input.tags)] };
      state.snippets = [...state.snippets.filter((x) => x.id !== saved.id), saved];
      ctx.touch();
      return saved;
    },
    snippet_delete: async (id) => {
      ctx.needUnlocked();
      if (!state.snippets.some((x) => x.id === id)) fail("not_found");
      state.snippets = state.snippets.filter((x) => x.id !== id);
      ctx.touch();
    },
  };
}
