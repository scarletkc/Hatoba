import { describe, expect, it } from "vitest";
import { translate, type Locale, type MessageKey, type Params } from "@/i18n";
import { composeMessage, fileRevertNote, noteBlock, parseMessage } from "@/lib/ai/attachments";
import { noteLabel, noteTitle, shownNotes } from "./notes";

const tr = (locale: Locale) => (key: MessageKey, params?: Params) => translate(locale, key, params);

describe("notes as dividers", () => {
  it("say that the user stopped the reply before the message", () => {
    const note = { kind: "interrupted" } as const;
    expect(noteLabel(tr("en"), note)).toBe("Previous reply stopped");
    expect(noteTitle(tr("en"), note)).toBe("Previous reply stopped");
    expect(noteLabel(tr("zh-CN"), note)).toBe("上一条回复已被停止");
    expect(noteLabel(tr("ja"), note)).toBe("前の返信は停止されました");
  });

  it("say where the conversation moved and where it was", () => {
    const note = { kind: "host_change", from: "staging-web", to: "prod-db" } as const;
    expect(noteLabel(tr("zh-CN"), note)).toBe("已转到 prod-db（之前在 staging-web）");
    expect(noteLabel(tr("en"), note)).toBe("Moved to prod-db (was on staging-web)");
    expect(noteTitle(tr("en"), note)).toBe("Moved to prod-db (was on staging-web)");
    expect(noteLabel(tr("en"), { ...note, from: "" })).toBe("Moved to prod-db (was on Deleted host)");
  });

  it("name models by their names, with the IDs in the tooltip", () => {
    const note = {
      kind: "model_change",
      from: "Claude Sonnet 5.5 (claude-sonnet-5-5)",
      to: "Claude Opus 5.5 (claude-opus-5-5)",
    } as const;
    expect(noteLabel(tr("zh-CN"), note)).toBe("已切换到 Claude Opus 5.5（之前是 Claude Sonnet 5.5）");
    expect(noteLabel(tr("en"), note)).toBe("Switched to Claude Opus 5.5 (was Claude Sonnet 5.5)");
    expect(noteTitle(tr("en"), note)).toBe(
      "Switched to Claude Opus 5.5 (claude-opus-5-5) (was Claude Sonnet 5.5 (claude-sonnet-5-5))",
    );
    expect(noteLabel(tr("en"), { ...note, from: "qwen3:8b" })).toBe("Switched to Claude Opus 5.5 (was qwen3:8b)");
  });

  it("say whether a terminal became available or went away", () => {
    const attached = { kind: "terminal_change", to: "attached" } as const;
    const detached = { kind: "terminal_change", to: "detached" } as const;
    expect(noteLabel(tr("en"), attached)).toBe("Terminal now available");
    expect(noteLabel(tr("en"), detached)).toBe("Terminal no longer available");
    expect(noteTitle(tr("en"), detached)).toBe("Terminal no longer available");
    expect(noteLabel(tr("zh-CN"), attached)).toBe("终端已可用");
    expect(noteLabel(tr("zh-CN"), detached)).toBe("终端不再可用");
    expect(noteLabel(tr("ja"), attached)).toBe("ターミナルを使えるようになりました");
    expect(noteLabel(tr("ja"), detached)).toBe("ターミナルを使えなくなりました");
  });

  it("name the permission mode the message was sent in", () => {
    const auto = { kind: "permission_mode", mode: "auto" } as const;
    expect(noteLabel(tr("en"), auto)).toBe("Permission mode: Auto");
    expect(noteLabel(tr("zh-CN"), auto)).toBe("权限模式：自动批准");
    expect(noteLabel(tr("ja"), auto)).toBe("権限モード：自動承認");
    expect(noteLabel(tr("en"), { ...auto, mode: "bypass" })).toBe("Permission mode: Bypass");
    expect(noteLabel(tr("en"), { ...auto, mode: "manual" })).toBe("Permission mode: Manual approval");
  });

  it("name the file whose change the user reverted", () => {
    const note = fileRevertNote("/etc/nginx/nginx.conf", "toolu_01", "edit_file", false);
    expect(noteLabel(tr("en"), note)).toBe("Reverted the change to /etc/nginx/nginx.conf");
    expect(noteLabel(tr("zh-CN"), note)).toBe("已撤销对 /etc/nginx/nginx.conf 的修改");
    expect(noteLabel(tr("ja"), note)).toBe("/etc/nginx/nginx.conf への変更を元に戻しました");
    expect(noteTitle(tr("en"), note)).toBe("Reverted the change to /etc/nginx/nginx.conf");
  });

  it("come out of a stored message in order, apart from its bubble", () => {
    const stored = composeMessage(
      "Why?",
      [{ kind: "paste", lines: 1, text: "x" }],
      [
        { kind: "model_change", from: "A (a)", to: "B (b)" },
        { kind: "terminal_change", to: "attached" },
        { kind: "host_change", from: "one", to: "two" },
        { kind: "interrupted" },
      ],
    );
    const parts = parseMessage(stored);
    expect(parts.notes.map((n) => noteLabel(tr("en"), n))).toEqual([
      "Previous reply stopped",
      "Moved to two (was on one)",
      "Terminal now available",
      "Switched to B (was A)",
    ]);
    expect(parts.typed).toBe("Why?");
    expect(parts.attachments).toHaveLength(1);
  });
});

describe("the list of deferred MCP tools", () => {
  // `deferred::list_block` in crates/hatoba-ai/src/mcp/deferred.rs.
  const stored =
    '<mcp_tools servers="2" tools="3">\nThe MCP tools you can call with call_mcp_tool from this message on, by server.\n- files (2 tools): mcp__files__echo, mcp__files__env\n- web (1 tool): mcp__web__lookup\n</mcp_tools>\n\nhello';

  it("is a note before the message, read back with its counts", () => {
    const parts = parseMessage(stored);
    expect(parts.typed).toBe("hello");
    expect(parts.notes).toEqual([
      {
        kind: "mcp_tools",
        servers: 2,
        tools: 3,
        body: "The MCP tools you can call with call_mcp_tool from this message on, by server.\n- files (2 tools): mcp__files__echo, mcp__files__env\n- web (1 tool): mcp__web__lookup",
      },
    ]);
    expect(composeMessage("hello", [], parts.notes)).toBe(stored);
    expect(parseMessage(stored.replace('tools="3"', 'tools="x"')).notes).toEqual([]);
  });

  it("comes after the other notes", () => {
    const list = {
      kind: "mcp_tools",
      servers: 0,
      tools: 0,
      body: "No MCP tools are available from this message on.",
    } as const;
    const text = composeMessage("q", [], [list, { kind: "interrupted" }]);
    expect(text.startsWith("<interrupted>")).toBe(true);
    expect(parseMessage(text).notes.map((n) => n.kind)).toEqual(["interrupted", "mcp_tools"]);
  });

  it("says how many tools it lists", () => {
    const note = (tools: number) => ({ kind: "mcp_tools", servers: 1, tools, body: "" }) as const;
    expect(noteLabel(tr("en"), note(45))).toBe("Listed 45 MCP tools");
    expect(noteLabel(tr("en"), note(1))).toBe("Listed 1 MCP tool");
    expect(noteLabel(tr("en"), note(0))).toBe("No MCP tools available");
    expect(noteLabel(tr("zh-CN"), note(45))).toBe("列出了 45 个 MCP 工具");
    expect(noteLabel(tr("ja"), note(0))).toBe("使える MCP ツールはありません");
  });
});

describe("the list of skills", () => {
  // `skills_block` in crates/hatoba-ai/src/tools/notes.rs.
  const body =
    "The skills you can read with read_skill from this message on. This list replaces any earlier one.\n- hatoba: How Hatoba works.\n- nginx: Nginx checks.";
  const stored = `<skills count="2">\n${body}\n</skills>\n\nhello`;

  it("is a note before the message, after the others, read back with its count", () => {
    const parts = parseMessage(stored);
    expect(parts).toEqual({ notes: [{ kind: "skills", count: 2, body }], attachments: [], typed: "hello" });
    const list = { kind: "mcp_tools", servers: 0, tools: 0, body: "None." } as const;
    const text = composeMessage(
      "hello",
      [{ kind: "skill", name: "nginx", text: "Run nginx -t." }],
      [...parts.notes, list],
    );
    expect(
      text.endsWith(`${stored.slice(0, -"hello".length)}<skill name="nginx">\nRun nginx -t.\n</skill>\n\nhello`),
    ).toBe(true);
    expect(parseMessage(text).notes.map((n) => n.kind)).toEqual(["mcp_tools", "skills"]);
    expect(parseMessage(stored.replace('"2"', '"x"')).notes).toEqual([]);
  });

  it("says how many skills it lists", () => {
    const note = (count: number) => ({ kind: "skills", count, body: "" }) as const;
    expect(noteLabel(tr("en"), note(2))).toBe("Listed 2 skills");
    expect(noteLabel(tr("en"), note(1))).toBe("Listed 1 skill");
    expect(noteLabel(tr("en"), note(0))).toBe("No skills available");
    expect(noteLabel(tr("zh-CN"), note(2))).toBe("列出了 2 个技能");
    expect(noteLabel(tr("ja"), note(2))).toBe("スキルを 2 個一覧にしました");
  });
});

describe("the environment, the instructions and the host's notes", () => {
  // `environment_block`, `user_instructions_block` and `host_notes_block` in crates/hatoba-ai/src/tools.
  const environment = "<environment>\nToday's date is 2026-12-24.\n</environment>\n\n";
  const instructions = "<user_instructions>\nBe brief.\n</user_instructions>\n\n";
  const hostNotes = '<host_notes host="prod-db">\nPostgreSQL 16.\n</host_notes>\n\n';
  const label = (stored: string) => shownNotes(parseMessage(stored).notes, false).map((n) => noteLabel(tr("en"), n));

  it("come after the lists and read back", () => {
    const stored = `${environment}${instructions}${hostNotes}hello`;
    const { notes, typed } = parseMessage(stored);
    expect(typed).toBe("hello");
    expect(notes.map((n) => n.kind)).toEqual(["environment", "user_instructions", "host_notes"]);
    const skills = { kind: "skills", count: 0, body: "None." } as const;
    expect(composeMessage("hello", [], [...[...notes].reverse(), skills])).toBe(`${noteBlock(skills)}\n\n${stored}`);
  });

  it("show a change of the instructions and the notes, and never the environment", () => {
    expect(label(`${environment}${instructions}${hostNotes}hello`)).toEqual([
      "Custom instructions updated",
      "AI notes of prod-db updated",
    ]);
    const none =
      "<user_instructions>\nThe user has no instructions from this message on. Earlier ones no longer apply.\n</user_instructions>\n\n<host_notes>\nThere are no host notes from this message on. Earlier ones no longer apply.\n</host_notes>\n\nhello";
    expect(label(none)).toEqual(["Custom instructions cleared", "AI notes of the host cleared"]);
  });

  it("leave out the notes of a host the conversation moved to, and all where the context starts", () => {
    const moved = composeMessage("", [], [{ kind: "host_change", from: "web", to: "prod-db" }]);
    expect(label(`${moved}${hostNotes}hello`)).toEqual(["Moved to prod-db (was on web)"]);
    expect(shownNotes(parseMessage(`${environment}${instructions}${hostNotes}hello`).notes, true)).toEqual([]);
  });
});

describe("the note of MCP servers that came or went, from older versions", () => {
  // As Hatoba 0.7.3 to 0.9.2 stored it.
  const stored =
    '<mcp_change available="2" unavailable="1">\nWith this message, the MCP servers whose tools you can call changed. Replies before it had the tools offered then, so what they said about MCP tools was true at the time.\nNow available:\n- Context7\n- Linear\nNo longer available:\n- GitHub\n</mcp_change>\n\nwhich MCP servers?';

  it("is neither typed text nor a divider", () => {
    expect(parseMessage(stored)).toEqual({ notes: [], attachments: [], typed: "which MCP servers?" });
    expect(parseMessage(`${composeMessage("", [], [{ kind: "interrupted" }])}${stored}`)).toEqual({
      notes: [{ kind: "interrupted" }],
      attachments: [],
      typed: "which MCP servers?",
    });
    const twice = stored.replace("which MCP servers?", stored);
    expect(parseMessage(twice)).toEqual({ notes: [], attachments: [], typed: stored });
    const odd = stored.replace('unavailable="1"', 'unavailable="x"');
    expect(parseMessage(odd).typed).toBe(odd);
  });
});
