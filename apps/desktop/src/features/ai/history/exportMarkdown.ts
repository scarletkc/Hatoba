import type { MessageKey, Params } from "@/i18n";
import type { AiConversationView, AiEntryView, AiToolCall } from "@/ipc/types";
import { formatTarget } from "@/session/quickConnect";
import { folderName, parseMessage, pathName, splitPermissionNote, type Attachment } from "@/lib/ai/attachments";
import { closedFence, fenced, quoted } from "./markdownText";
import { noteTitle, shownNotes } from "../messages/notes";
import { startingSetup } from "../messages/startingLists";
import { localName, placeLabel } from "@/lib/ai/place";
import { exitStatusOf, prettyArgs, shownCall, toolKind, toolLabel } from "../tools";
import { blankStop, endsStopped } from "../turn";

type ToolEntry = Extract<AiEntryView, { role: "tool" }>;
type Tr = (key: MessageKey, params?: Params) => string;

export interface ExportSource {
  conversation: AiConversationView;
  entries: AiEntryView[];
  host: { name: string; target: string } | null;
}

export interface ExportFormat {
  t: Tr;
  time: (ms: number) => string;
}

function callStatus(t: Tr, call: AiToolCall, result: ToolEntry | undefined): string {
  if (!result) return t("ai.call.notRun");
  switch (result.status) {
    case "ok": {
      const code = toolKind(call.name) === "run_command" ? exitStatusOf(result.content) : null;
      return code !== null ? t("ai.call.exit", { code }) : t("ai.call.done");
    }
    case "error":
      return t("ai.call.error");
    case "rejected":
      return t("ai.call.rejected");
    case "cancelled":
      return t("ai.call.cancelled");
  }
}

function attachmentLabel(t: Tr, a: Attachment): string {
  switch (a.kind) {
    case "diagnostics":
      return `**${t("ai.diagnostics", { host: placeLabel(t, a.host) })}**`;
    case "selection":
      return [
        `**${t("ai.selection", { n: a.lines })}**`,
        a.host && `\`${placeLabel(t, a.host)}\``,
        a.truncated && t("ai.selection.truncated"),
      ]
        .filter(Boolean)
        .join(" · ");
    case "paste":
      return `**${t("ai.paste", { n: a.lines })}**`;
    case "file":
      return `**${t("ai.file", { name: a.name, n: a.lines })}**`;
    case "host_file":
      return `**${t("ai.file", { name: pathName(a.path), n: a.lines })}** · \`${placeLabel(t, a.host)}\` · \`${a.path}\``;
    case "host_directory":
      return [
        `**${t("ai.mention.folderChip", { name: folderName(a.path), n: a.entries })}**`,
        `\`${placeLabel(t, a.host)}\``,
        `\`${a.path}\``,
        a.truncated && t("ai.selection.truncated"),
      ]
        .filter(Boolean)
        .join(" · ");
    case "mcp_resource":
      return `**${t("ai.file", { name: pathName(a.uri), n: a.lines })}** · \`${a.server}\` · \`${a.uri}\``;
    case "skill":
      return `**${t("ai.cmd.skillChip", { name: a.name })}**`;
    case "mcp_prompt":
      return `**${t("ai.cmd.promptChip", { name: a.name })}** · \`${a.server}\``;
  }
}

function toolCall(t: Tr, call: AiToolCall, result: ToolEntry | undefined): string {
  // A `call_mcp_tool` call as the MCP tool it names.
  const shown = shownCall(call);
  const parts = [
    `**${toolLabel(t, shown.name, shown.arguments)}** · ${callStatus(t, call, result)}`,
    `${t("ai.call.input")}:`,
    fenced(prettyArgs(shown.arguments) || "{}", "json"),
  ];
  if (result?.status === "rejected") {
    const reason = result.content.trim();
    if (reason) parts.push(`${t("ai.approval.reason")}:`, fenced(reason));
  } else if (result) {
    parts.push(`${t("ai.call.output")}:`, fenced(result.content || t("ai.call.noOutput")));
  }
  return parts.join("\n\n");
}

export function conversationMarkdown({ conversation, entries, host }: ExportSource, { t, time }: ExportFormat): string {
  const results = new Map<string, ToolEntry>();
  for (const e of entries) if (e.role === "tool") results.set(e.tool_call_id, e);

  const meta: string[] = [];
  if (host) meta.push(`- ${t("ai.export.host")}: ${host.name} (\`${host.target}\`)`);
  else if (conversation.host_id) meta.push(`- ${t("ai.export.host")}: ${t("ai.history.hostGone")}`);
  else if (conversation.quick_target)
    meta.push(`- ${t("ai.export.host")}: \`${formatTarget(conversation.quick_target)}\``);
  else if (conversation.local) meta.push(`- ${t("ai.export.host")}: ${placeLabel(t, localName(conversation.local))}`);
  meta.push(`- ${t("ai.export.created")}: ${time(conversation.created_at)}`);

  const blocks = [`# ${conversation.title || t("ai.untitled")}`, meta.join("\n")];
  const contextAt = conversation.context_start
    ? entries.findIndex((e) => e.entry_id === conversation.context_start)
    : -1;

  const setup = startingSetup(entries);
  entries.forEach((entry, i) => {
    if (i === contextAt && i > 0) blocks.push("---", `*${t("ai.outsideContext")}*`);
    switch (entry.role) {
      case "user": {
        const { notes, attachments, typed } = parseMessage(entry.text);
        for (const n of shownNotes(notes, setup.has(entry.entry_id)))
          if (n.kind !== "terminal_state") blocks.push(`*${noteTitle(t, n)}*`);
        blocks.push(`## ${t("ai.export.you")}`);
        for (const n of notes) {
          if (n.kind !== "terminal_state") continue;
          const label = [
            `**${noteTitle(t, n)}**`,
            n.host && `\`${placeLabel(t, n.host)}\``,
            n.alternate && t("ai.note.screen.fullScreen"),
          ];
          blocks.push(label.filter(Boolean).join(" · "), fenced(n.body));
        }
        for (const a of attachments) blocks.push(attachmentLabel(t, a), fenced(a.text));
        blocks.push(typed);
        break;
      }
      case "assistant": {
        if (blankStop(entry)) break;
        blocks.push(`## ${t("ai.export.assistant")} · ${entry.model_id}`);
        if (entry.reasoning?.trim()) blocks.push(quoted(`**${t("ai.reasoning")}**\n\n${entry.reasoning.trim()}`));
        if (entry.text.trim()) blocks.push(closedFence(entry.text.trim()));
        for (const call of entry.tool_calls) blocks.push(toolCall(t, call, results.get(call.id)));
        if (!entry.text.trim() && entry.tool_calls.length === 0) blocks.push(`*${t("ai.emptyReply")}*`);
        break;
      }
      case "summary":
        blocks.push(`## ${t("ai.summary")}`, splitPermissionNote(entry.text).summary.trim());
        break;
      case "tool":
        break;
    }
  });
  if (endsStopped(entries)) blocks.push(`*${t("ai.outcome.stopped")}*`);
  return `${blocks.join("\n\n")}\n`;
}
