import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { act, useRef, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { controlStyles, overlayStyles, patternStyles } from "@hatoba/ui";
import commandMenu from "@/features/ai/composer/CommandMenu.module.css";
import hosts from "@/features/hosts/HostsPage.module.css";
import suggestions from "@/features/terminal/Suggestions.module.css";
import type { LiveSession } from "@/session/session";

/**
 * The lists that complete what is typed highlight as Menu does (docs/design.md): on macOS in the accent
 * color with everything on the row in white, elsewhere in the neutral fill. The lists are rendered with
 * their real stylesheets, so a part of a row that keeps a color of its own fails here.
 */

vi.mock("@/ipc/api", async (importActual) => ({
  ...(await importActual<typeof import("@/ipc/api")>()),
  api: {
    // A skill's row has an icon, a name, a description and a badge. A built-in command's can have arguments.
    ai_skill_commands: async () => [{ name: "deploy", description: "Ship a release" }],
    mcp_servers_list: async () => [],
    mcp_warm: async () => {},
  },
}));
// The app store follows the system theme from its first import; jsdom has no matchMedia.
vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
Element.prototype.scrollIntoView = vi.fn();

const { useVaultData } = await import("@/app/data");
const { useCommandMenu } = await import("@/features/ai/composer/CommandMenu");
const { RecentSuggestions } = await import("@/features/hosts/HostsRows");
const { SuggestionList } = await import("@/features/terminal/Suggestions");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SRC = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const UI_SRC = resolve(dirname(createRequire(import.meta.url).resolve("@hatoba/ui/tokens.css")), "..");

/** A module's stylesheet under the class names the components get. */
function moduleCss(path: string, names: CSSModuleClasses): string {
  const css = readFileSync(path, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  return css.replace(/\.([a-zA-Z][\w-]*)/g, (all, name: string) => (names[name] ? `.${names[name]}` : all));
}

beforeAll(() => {
  document.head.appendChild(document.createElement("style")).textContent = [
    readFileSync(resolve(UI_SRC, "styles/tokens.css"), "utf8"),
    readFileSync(resolve(SRC, "styles/tokens.css"), "utf8"),
    moduleCss(resolve(UI_SRC, "controls.module.css"), controlStyles),
    moduleCss(resolve(UI_SRC, "overlay.module.css"), overlayStyles),
    moduleCss(resolve(UI_SRC, "patterns.module.css"), patternStyles),
    moduleCss(resolve(SRC, "features/ai/composer/CommandMenu.module.css"), commandMenu),
    moduleCss(resolve(SRC, "features/hosts/HostsPage.module.css"), hosts),
    moduleCss(resolve(SRC, "features/terminal/Suggestions.module.css"), suggestions),
    "body { color: var(--fg); }",
  ].join("\n");
});

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
  delete document.documentElement.dataset.platform;
  useVaultData.setState({ snippets: [] });
});

async function render(ui: ReactNode) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  // Async, so what the list reads when it opens is there too.
  await act(async () => root.render(ui));
  unmount = () => {
    root.unmount();
    host.remove();
  };
}

/** jsdom applies the cascade but leaves var() in the values it computes. */
function computed(el: Element, prop: string): string {
  const style = getComputedStyle(el);
  let value = style.getPropertyValue(prop);
  while (value.includes("var("))
    value = value.replace(/var\((--[\w-]+)\)/g, (_, name: string) => style.getPropertyValue(name));
  return value;
}

const token = (name: string) => computed(document.documentElement, name);
const activeRow = () => document.querySelector('[role="option"][aria-selected="true"]')!;

/** The color of each text and icon on the row, by what it shows. */
function colors(row: Element): Record<string, string> {
  const drawn = [row, ...row.querySelectorAll("*")].filter(
    (el) => el.tagName === "I" || [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE),
  );
  return Object.fromEntries(drawn.map((el) => [el.textContent || el.className, computed(el, "color")]));
}

function AiInput({ draft }: { draft: string }) {
  const input = useRef<HTMLTextAreaElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [slot] = useState({ draft, mcpOff: [] });
  const menu = useCommandMenu({
    slotId: "t1",
    slot,
    input,
    box,
    setDraft: () => {},
    run: () => {},
    onLocalFiles: () => {},
  });
  return (
    <div ref={box}>
      <textarea ref={input} defaultValue={draft} onClick={menu.onCaret} />
      {menu.element}
    </div>
  );
}

async function openCommandMenu(draft: string) {
  await render(<AiInput draft={draft} />);
  const input = document.querySelector("textarea")!;
  await act(async () => {
    input.setSelectionRange(input.value.length, input.value.length);
    input.click();
  });
}

async function openSuggestions(typed: string) {
  useVaultData.setState({ snippets: [{ id: "a", name: "Disk", command: "df -h", tags: [] }] });
  const history = ["git status"];
  const session = {
    tabId: "t1",
    focus: () => {},
    listContext: () => ({ typed, cursor: { left: 0, top: 0, height: 16 } }),
    commandHistory: () => history,
  };
  await render(
    <SuggestionList session={session as unknown as LiveSession} button={null} onSave={() => {}} onClose={() => {}} />,
  );
}

const openRecents = () =>
  render(
    <RecentSuggestions
      targets={[{ username: "root", address: "10.0.0.5", port: 2222 }]}
      active={0}
      title="Recent"
      removeLabel="Forget"
      onHover={() => {}}
      onConnect={() => {}}
      onRemove={() => {}}
    />,
  );

describe.each([
  { list: "the / menu's skills", open: () => openCommandMenu("/deploy"), parts: 4 },
  { list: "the / menu's commands", open: () => openCommandMenu("/btw"), parts: 4 },
  { list: "the terminal's snippets", open: () => openSuggestions("df"), parts: 2 },
  { list: "the terminal's history", open: () => openSuggestions("git"), parts: 2 },
  { list: "the recent quick connections", open: openRecents, parts: 5 },
])("the highlighted row of $list", ({ open, parts }) => {
  it("is the accent color with all it holds in white on macOS", async () => {
    document.documentElement.dataset.platform = "macos";
    await open();
    const row = activeRow();
    expect(computed(row, "background")).toBe(token("--accent"));
    const drawn = colors(row);
    expect(Object.keys(drawn).length).toBeGreaterThanOrEqual(parts);
    expect([...new Set(Object.values(drawn))], JSON.stringify(drawn)).toEqual([token("--fg-on-accent")]);
  });

  it.each(["windows", "linux"])("is the neutral fill with the usual text colors on %s", async (platform) => {
    document.documentElement.dataset.platform = platform;
    await open();
    const row = activeRow();
    expect(computed(row, "background")).toBe(token("--fill"));
    expect(computed(row, "color")).toBe(token("--fg"));
    expect(Object.values(colors(row))).not.toContain(token("--fg-on-accent"));
  });
});
