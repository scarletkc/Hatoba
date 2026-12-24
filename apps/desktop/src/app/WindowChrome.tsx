import { useEffect, useRef, useState, type ButtonHTMLAttributes } from "react";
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

function CaptionButton({
  label,
  tooltip = true,
  className,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; tooltip?: boolean }) {
  return (
    <Tooltip label={label} disabled={!tooltip} whileLocked>
      {/* eslint-disable-next-line no-restricted-syntax -- stands in for the system's own caption button */}
      <button type="button" className={cx(s.captionButton, className)} {...rest} />
    </Tooltip>
  );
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
      <CaptionButton label={t("window.minimize")} onClick={() => void currentWindow().then((w) => w?.minimize())}>
        {glyph(s.glyphMin)}
      </CaptionButton>
      <CaptionButton
        label={maximized ? t("window.restore") : t("window.maximize")}
        // On Windows the Snap Layouts flyout opens there instead, as on native windows.
        tooltip={platform !== "windows"}
        onClick={() => void currentWindow().then((w) => w?.toggleMaximize())}
        onMouseEnter={() => {
          if (platform !== "windows") return;
          snapTimer.current = window.setTimeout(() => void api.window_snap_overlay().catch(() => {}), 650);
        }}
        onMouseLeave={() => window.clearTimeout(snapTimer.current)}
      >
        {maximized ? glyph(s.glyphRestore) : glyph(s.glyphMax)}
      </CaptionButton>
      <CaptionButton
        label={t("window.close")}
        className={s.captionClose}
        onClick={() => void currentWindow().then((w) => w?.close())}
      >
        {glyph(s.glyphClose)}
      </CaptionButton>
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
