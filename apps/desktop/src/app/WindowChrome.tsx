import { useEffect, useRef, useState } from "react";
import { Tooltip } from "@hatoba/ui";
import { useT } from "@/i18n";
import { api, isTauri } from "@/ipc/api";
import { cx } from "@/lib/cx";
import { useApp } from "./store";
// The caption buttons' rules stay with the title bar's, which shows the same buttons.
import s from "./TitleBar.module.css";

async function currentWindow() {
  if (!isTauri()) return null;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

/** Hovering maximize shows Snap Layouts. */
export function WindowControls() {
  const t = useT();
  const platform = useApp((st) => st.info.platform);
  const [maximized, setMaximized] = useState(false);
  const [focused, setFocused] = useState(true);
  const snapTimer = useRef<number | undefined>(undefined);

  useEffect(() => {
    let disposed = false;
    let resizeTimer: number | undefined;
    const unlisten: (() => void)[] = [];
    const register = async (pending: Promise<() => void>) => {
      const un = await pending;
      if (disposed) un();
      else unlisten.push(un);
    };
    void currentWindow().then(async (w) => {
      if (!w || disposed) return;
      const maximizedNow = await w.isMaximized();
      if (disposed) return;
      setMaximized(maximizedNow);
      const checkMaximized = () => {
        if (disposed) return;
        window.clearTimeout(resizeTimer);
        resizeTimer = window.setTimeout(() => {
          resizeTimer = undefined;
          if (disposed) return;
          void w.isMaximized().then((next) => {
            if (!disposed) setMaximized(next);
          });
        }, 80);
      };
      await register(w.onResized(checkMaximized));
      if (disposed) return;
      await register(
        w.onFocusChanged(({ payload }) => {
          if (!disposed) setFocused(payload);
        }),
      );
    });
    return () => {
      disposed = true;
      window.clearTimeout(resizeTimer);
      window.clearTimeout(snapTimer.current);
      unlisten.forEach((u) => u());
    };
  }, []);

  if (platform === "macos") return null;
  // Glyphs are drawn with CSS so they look the same with or without Segoe Fluent Icons installed.
  const glyph = (className: string) => <span className={className} />;

  return (
    <div className={cx(s.caption, !focused && s.captionInactive)}>
      <Tooltip label={t("window.minimize")} whileLocked>
        <button
          type="button"
          className={s.captionButton}
          onClick={() => void currentWindow().then((w) => w?.minimize())}
        >
          {glyph(s.glyphMin)}
        </button>
      </Tooltip>
      {/* On Windows the Snap Layouts flyout opens there instead, as on native windows. */}
      <Tooltip
        label={maximized ? t("window.restore") : t("window.maximize")}
        disabled={platform === "windows"}
        whileLocked
      >
        <button
          type="button"
          className={s.captionButton}
          onClick={() => void currentWindow().then((w) => w?.toggleMaximize())}
          onMouseEnter={() => {
            if (platform !== "windows") return;
            snapTimer.current = window.setTimeout(() => void api.window_snap_overlay().catch(() => {}), 650);
          }}
          onMouseLeave={() => window.clearTimeout(snapTimer.current)}
        >
          {maximized ? glyph(s.glyphRestore) : glyph(s.glyphMax)}
        </button>
      </Tooltip>
      <Tooltip label={t("window.close")} whileLocked>
        <button
          type="button"
          className={cx(s.captionButton, s.captionClose)}
          onClick={() => void currentWindow().then((w) => w?.close())}
        >
          {glyph(s.glyphClose)}
        </button>
      </Tooltip>
    </div>
  );
}

/** On macOS the native traffic lights sit on top of it. */
export function WindowChrome({ transparent = true }: { transparent?: boolean }) {
  return (
    <div
      data-tauri-drag-region
      style={{
        position: "absolute",
        top: 0,
        left: 0,
        right: 0,
        height: "var(--titlebar-height)",
        display: "flex",
        justifyContent: "flex-end",
        background: transparent ? "transparent" : "var(--win)",
        zIndex: 10,
      }}
    >
      <WindowControls />
    </div>
  );
}
