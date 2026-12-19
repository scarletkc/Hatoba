import { useCallback, useEffect, useState } from "react";
import { Menu, toast, useOverlaysLocked, type MenuAnchor, type MenuEntry } from "@hatoba/ui";
import { useT } from "@/i18n";
import { writeClipboard } from "@/lib/clipboard";
import { shortcutLabel, type Platform } from "@/lib/platform";
import { fieldEntries, textFieldOf } from "./editEntries";

export function ContextMenuHost({ platform }: { platform: Platform }) {
  const t = useT();
  const locked = useOverlaysLocked();
  const [menu, setMenu] = useState<{ anchor: MenuAnchor; entries: MenuEntry[]; onLockScreen: boolean } | null>(null);
  const close = useCallback(() => setMenu(null), []);

  useEffect(() => {
    const onContextMenu = (e: MouseEvent) => {
      // The hosts list, the terminal, the file browser and others have opened their own menu.
      if (e.defaultPrevented || (import.meta.env.DEV && e.shiftKey)) return;
      e.preventDefault();
      const field = textFieldOf(e.target);
      let entries: MenuEntry[] = [];
      if (field) entries = fieldEntries(field, t, platform);
      else {
        const selection = window.getSelection();
        const text = selection?.toString() ?? "";
        if (text.trim() && e.target instanceof Node && selection?.containsNode(e.target, true))
          entries = [
            {
              label: t("edit.copy"),
              shortcut: shortcutLabel(platform, "Ctrl+C", "⌘C"),
              onSelect: () => void writeClipboard(text).catch(() => toast(t("clipboard.unavailable"), "error")),
            },
          ];
      }
      setMenu(entries.length > 0 ? { anchor: { x: e.clientX, y: e.clientY }, entries, onLockScreen: locked } : null);
    };
    window.addEventListener("contextmenu", onContextMenu);
    return () => window.removeEventListener("contextmenu", onContextMenu);
  }, [t, platform, locked]);

  if (!menu) return null;
  // One opened on the lock screen is the master password field's. One opened before locking closes
  // with the lock: its Copy holds text selected in the vault's pages.
  return (
    <Menu anchor={menu.anchor} entries={menu.entries} onClose={close} minWidth={160} whileLocked={menu.onLockScreen} />
  );
}
