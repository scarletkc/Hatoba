import { toast, type MenuRow } from "@hatoba/ui";
import type { MessageKey } from "@/i18n";
import { readClipboard, writeClipboard } from "@/lib/clipboard";
import { shortcutLabel, type Platform } from "@/lib/platform";

export type TextField = HTMLInputElement | HTMLTextAreaElement;

const TEXT_INPUTS = new Set(["text", "search", "password", "email", "url", "tel", "number"]);

export function textFieldOf(target: EventTarget | null): TextField | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest("input, textarea");
  if (el instanceof HTMLTextAreaElement) return el;
  if (el instanceof HTMLInputElement && TEXT_INPUTS.has(el.type)) return el;
  return null;
}

export function fieldEntries(field: TextField, t: (key: MessageKey) => string, platform: Platform): MenuRow[] {
  // Null in a number field, which has no text selection to read.
  const start = field.selectionStart;
  const end = field.selectionEnd;
  const selected = start !== null && end !== null ? field.value.slice(start, end) : "";
  const editable = !field.readOnly && !field.disabled;
  const secret = field.type === "password";
  // The clipboard answers later, by when the focus may be elsewhere: put it and the selection back before editing.
  const restore = () => {
    field.focus();
    if (start !== null && end !== null) field.setSelectionRange(start, end);
  };
  const key = (k: string) => shortcutLabel(platform, `Ctrl+${k}`, `⌘${k}`);
  const denied = () => toast(t("clipboard.unavailable"), "error");
  return [
    {
      label: t("edit.cut"),
      shortcut: key("X"),
      disabled: !selected || !editable || secret,
      onSelect: () =>
        void writeClipboard(selected).then(() => {
          restore();
          document.execCommand("delete");
        }, denied),
    },
    {
      label: t("edit.copy"),
      shortcut: key("C"),
      disabled: !selected || secret,
      onSelect: () => void writeClipboard(selected).catch(denied),
    },
    {
      label: t("edit.paste"),
      shortcut: key("V"),
      disabled: !editable,
      onSelect: () => void paste(field, restore).catch(denied),
    },
    { kind: "separator" },
    {
      label: t("edit.selectAll"),
      shortcut: key("A"),
      disabled: !field.value,
      onSelect: () => {
        field.focus();
        field.select();
      },
    },
  ];
}

async function paste(field: TextField, restore: () => void) {
  const text = await readClipboard();
  if (!text) return;
  restore();
  // The field's own paste handling goes first: the AI input turns a long paste into an attachment.
  const data = new DataTransfer();
  data.setData("text/plain", text);
  const event = new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true });
  if (field.dispatchEvent(event)) document.execCommand("insertText", false, text);
}
