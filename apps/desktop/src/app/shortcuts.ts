import { useEffect } from "react";
import { focusOwner } from "@hatoba/ui";
import type { Platform } from "@/lib/platform";
import { isEcho } from "./keyEcho";

export type ShortcutAction =
  | "search"
  | "newTab"
  | "newLocal"
  | "closeTab"
  | "nextTab"
  | "prevTab"
  | "settings"
  | "lock"
  | "aiPanel"
  | "sidebar"
  | "back"
  | "forward";

/**
 * On Windows/Linux every app shortcut uses Ctrl+Shift so that plain Ctrl+letter always reaches the
 * remote shell (Ctrl+L, Ctrl+W, Ctrl+K…). Exceptions are Ctrl+Tab, Ctrl+, and Ctrl+K while focus is
 * outside the terminal. On macOS ⌘K likewise searches hosts only outside the terminal; inside it
 * clears the terminal (session.ts). Alt+← and Alt+→ go back and forward only outside the terminal, as
 * shells move by words with them.
 */
export function matchShortcut(e: KeyboardEvent, platform: Platform, inTerminal: boolean): ShortcutAction | null {
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  if (platform === "macos") {
    if (e.ctrlKey && key === "Tab") return e.shiftKey ? "prevTab" : "nextTab";
    if (e.ctrlKey && e.shiftKey && !e.metaKey && !e.altKey && e.code === "Backquote") return "newLocal";
    // ⌃⌘S, as Apple's guidelines give Show Sidebar.
    if (e.ctrlKey && e.metaKey && !e.shiftKey && !e.altKey && e.code === "KeyS") return "sidebar";
    if (!e.metaKey || e.altKey || e.ctrlKey) return null;
    if (!e.shiftKey) {
      if (key === "[") return "back";
      if (key === "]") return "forward";
      // Where a layout types brackets with ⌥, by the keys that type them on US English, unless the key
      // zooms there, as + does on German and = on Dvorak.
      if (e.code === "BracketLeft" && !matchZoom(e, platform)) return "back";
      if (e.code === "BracketRight" && !matchZoom(e, platform)) return "forward";
    }
    if (key === "k") return e.shiftKey || !inTerminal ? "search" : null;
    if (key === "t" && !e.shiftKey) return "newTab";
    if (key === "w" && !e.shiftKey) return "closeTab";
    if (key === "," && !e.shiftKey) return "settings";
    if (key === "l" && !e.shiftKey) return "lock";
    if (key === "a" && e.shiftKey) return "aiPanel";
    return null;
  }
  if (e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && !inTerminal) {
    if (key === "ArrowLeft") return "back";
    if (key === "ArrowRight") return "forward";
  }
  if (!e.ctrlKey || e.altKey || e.metaKey) return null;
  if (key === "Tab") return e.shiftKey ? "prevTab" : "nextTab";
  if (key === "," && !e.shiftKey) return "settings";
  if (e.shiftKey) {
    // With Shift held, e.key is the shifted character; use e.code for letters.
    switch (e.code) {
      case "KeyK":
        return "search";
      case "KeyT":
        return "newTab";
      case "KeyW":
        return "closeTab";
      case "KeyL":
        return "lock";
      case "KeyA":
        return "aiPanel";
      case "KeyS":
        return "sidebar";
      case "Backquote":
        return "newLocal";
    }
    return null;
  }
  if (key === "k" && !inTerminal) return "search";
  return null;
}

export type ZoomAction = "in" | "out" | "reset";

/**
 * They go by the character typed, so the number pad's + - 0 count and so do layouts that type = with
 * Shift. Ctrl+Shift+- types `_` and still reaches the terminal as `^_`, and Ctrl+0 on the number pad
 * with Num Lock off is Ctrl+Insert, which copies.
 */
export function matchZoom(e: KeyboardEvent, platform: Platform): ZoomAction | null {
  const mod = platform === "macos" ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  if (!mod || e.altKey || e.isComposing) return null;
  switch (e.key) {
    case "=":
    case "+":
      return "in";
    case "-":
      return "out";
    case "0":
      return "reset";
  }
  return null;
}

export function isAppShortcut(e: KeyboardEvent, platform: Platform): boolean {
  return matchShortcut(e, platform, true) !== null || matchZoom(e, platform) !== null;
}

export function useShortcuts(platform: Platform, handler: (action: ShortcutAction) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const inTerminal = !!focusOwner(e.target as Element | null)?.closest?.(".xterm");
      const action = matchShortcut(e, platform, inTerminal);
      if (!action) return;
      e.preventDefault();
      e.stopPropagation();
      if (!isEcho(action, "key")) handler(action);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [platform, handler]);
}
