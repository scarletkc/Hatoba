import { toast, type MenuRow } from "@hatoba/ui";
import type { MessageKey } from "@/i18n";
import { writeClipboard } from "@/lib/clipboard";
import { shortcutLabel, type Platform } from "@/lib/platform";
import { getSession } from "@/session/session";
import { fieldEntries, textFieldOf, type TextField } from "./editEntries";
import { useTabs } from "./tabs";

/**
 * The app menu's Edit items for what had the focus before the menu: a text field, the terminal, or
 * text selected on the page. The rest stay in the menu, disabled, as the platforms' menus keep them.
 */
export function appEditEntries(target: Element | null, t: (key: MessageKey) => string, platform: Platform): MenuRow[] {
  const key = (k: string) => shortcutLabel(platform, `Ctrl+${k}`, `⌘${k}`);
  const redoKey = platform === "windows" ? "Ctrl+Y" : shortcutLabel(platform, "Ctrl+Shift+Z", "⇧⌘Z");
  const denied = () => toast(t("clipboard.unavailable"), "error");
  const off = (label: string, shortcut?: string): MenuRow => ({ label, shortcut, disabled: true, onSelect: () => {} });
  // In the terminal Ctrl+Z and the rest go to the remote shell, so its rows show no keys.
  const history = (field: TextField | null, keys = true): MenuRow[] => {
    const editable = field !== null && !field.readOnly && !field.disabled;
    const run = (command: "undo" | "redo") => () => {
      field?.focus();
      document.execCommand(command);
    };
    // The page keeps one history for all its fields, as Ctrl+Z does.
    const can = (command: "undo" | "redo") => editable && document.queryCommandEnabled(command);
    return [
      {
        label: t("appMenu.undo"),
        shortcut: keys ? key("Z") : undefined,
        disabled: !can("undo"),
        onSelect: run("undo"),
      },
      { label: t("appMenu.redo"), shortcut: keys ? redoKey : undefined, disabled: !can("redo"), onSelect: run("redo") },
      { kind: "separator" },
    ];
  };

  const term = target?.closest(".xterm");
  const tabId = useTabs.getState().active;
  const session = term ? getSession(tabId) : undefined;
  if (session && session.term.element?.contains(target ?? null)) {
    const connected = useTabs.getState().tabs.find((x) => x.id === tabId)?.status === "connected";
    const termKey = (k: string) => shortcutLabel(platform, `Ctrl+Shift+${k}`, `⌘${k}`);
    return [
      ...history(null, false),
      off(t("edit.cut")),
      {
        label: t("edit.copy"),
        shortcut: termKey("C"),
        disabled: !session.term.hasSelection(),
        onSelect: () => void session.copySelection(true).then(() => session.focus()),
      },
      {
        label: t("edit.paste"),
        shortcut: termKey("V"),
        disabled: !connected,
        onSelect: () => void session.pasteFromClipboard(),
      },
      { kind: "separator" },
      {
        label: t("edit.selectAll"),
        onSelect: () => {
          session.term.selectAll();
          session.focus();
        },
      },
    ];
  }

  const field = textFieldOf(target);
  if (field) return [...history(field), ...fieldEntries(field, t, platform)];

  const text = window.getSelection()?.toString() ?? "";
  return [
    ...history(null),
    off(t("edit.cut"), key("X")),
    {
      label: t("edit.copy"),
      shortcut: key("C"),
      disabled: !text.trim(),
      onSelect: () => void writeClipboard(text).catch(denied),
    },
    off(t("edit.paste"), key("V")),
    { kind: "separator" },
    off(t("edit.selectAll"), key("A")),
  ];
}
