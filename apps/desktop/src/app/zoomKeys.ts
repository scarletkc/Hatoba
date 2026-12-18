import { useEffect, type RefObject } from "react";
import { focusOwner, toast } from "@hatoba/ui";
import { beginAiSettingsSave, endAiSettingsSave, noteAiSettingsEdit, useAi } from "@/features/ai/store";
import { AI_TEXT_SIZE_DEFAULT, AI_TEXT_SIZE_MAX, AI_TEXT_SIZE_MIN } from "@/lib/ai/textSize";
import { t } from "@/i18n";
import { api } from "@/ipc/api";
import type { Platform } from "@/lib/platform";
import { ZOOM_STEPS } from "@/lib/zoom";
import {
  beginTermSave,
  defaultTerminalSettings,
  endTermSave,
  FONT_SIZE_MAX,
  FONT_SIZE_MIN,
  noteTermEdit,
  useTermSettings,
} from "@/session/theme";
import { errorMessage } from "./errors";
import { isEcho } from "./keyEcho";
import { matchZoom, type ZoomAction } from "./shortcuts";
import { currentZoomTarget, useApp } from "./store";
import { showZoomHud } from "./ZoomHud";

export type ZoomTarget = "terminal" | "ai" | "interface";

export function zoomTarget(el: Element | null): ZoomTarget {
  if (el?.closest(".xterm")) return "terminal";
  if (el?.closest("[data-zoom='ai']")) return "ai";
  return "interface";
}

export function nextZoom(current: number, action: ZoomAction, max: number): number {
  if (action === "reset") return 100;
  const next = action === "in" ? ZOOM_STEPS.find((s) => s > current) : ZOOM_STEPS.findLast((s) => s < current);
  return Math.min(next ?? current, max);
}

export function nextSize(
  current: number,
  action: ZoomAction,
  { min, max, reset }: { min: number; max: number; reset: number },
): number {
  if (action === "reset") return reset;
  return Math.min(max, Math.max(min, current + (action === "in" ? 1 : -1)));
}

/**
 * Saves the latest value passed, one save at a time: keys held down or a fast wheel set many sizes,
 * and only the last one needs to reach the store.
 */
function latestSaver<V>(
  save: (v: V) => Promise<unknown>,
  hooks?: { onStart?: () => void; onEnd?: (failed: boolean) => void },
): (v: V) => void {
  let pending: { v: V } | null = null;
  let saving = false;
  return (v) => {
    pending = { v };
    if (saving) return;
    saving = true;
    hooks?.onStart?.();
    void (async () => {
      let failed = false;
      while (pending) {
        const { v: next } = pending;
        pending = null;
        try {
          await save(next);
        } catch (e) {
          failed = true;
          toast(errorMessage(t, e), "error");
        }
      }
      saving = false;
      hooks?.onEnd?.(failed);
    })();
  };
}

const saveFontSize = latestSaver((font_size: number) => api.settings_save({ terminal: { font_size } }), {
  onStart: beginTermSave,
  onEnd: endTermSave,
});
const saveAiTextSize = latestSaver((text_size: number) => api.ai_settings_save({ text_size }), {
  onStart: beginAiSettingsSave,
  onEnd: endAiSettingsSave,
});

async function zoomInterface(action: ZoomAction) {
  const app = useApp.getState();
  const base = currentZoomTarget();
  const next = nextZoom(base, action, app.zoom.max);
  if (next === base) {
    showZoomHud(`${base}%`, null);
    return;
  }
  showZoomHud(`${next}%`, null);
  const zoom = await app.setZoom(next);
  if (zoom.zoom !== next && currentZoomTarget() === zoom.zoom) showZoomHud(`${zoom.zoom}%`, null);
}

function zoomTerminal(action: ZoomAction, el: Element | null, platform: Platform) {
  const { settings } = useTermSettings.getState();
  const reset = defaultTerminalSettings(platform).font_size;
  const font_size = nextSize(settings.font_size, action, { min: FONT_SIZE_MIN, max: FONT_SIZE_MAX, reset });
  if (font_size !== settings.font_size) {
    noteTermEdit();
    useTermSettings.setState({ settings: { ...settings, font_size } });
    saveFontSize(font_size);
  }
  const term = el?.closest(".xterm")?.parentElement;
  showZoomHud(`${font_size} px`, term?.getBoundingClientRect() ?? null);
}

export function setAiTextSize(text_size: number) {
  const { catalog } = useAi.getState();
  const settings = catalog.settings;
  if (!settings || text_size === settings.text_size) return;
  noteAiSettingsEdit();
  useAi.setState({ catalog: { ...catalog, settings: { ...settings, text_size } } });
  saveAiTextSize(text_size);
}

function zoomAiText(action: ZoomAction, el: Element | null) {
  const settings = useAi.getState().catalog.settings;
  if (!settings) return;
  const text_size = nextSize(settings.text_size, action, {
    min: AI_TEXT_SIZE_MIN,
    max: AI_TEXT_SIZE_MAX,
    reset: AI_TEXT_SIZE_DEFAULT,
  });
  setAiTextSize(text_size);
  showZoomHud(`${text_size} px`, el?.closest("[data-zoom='ai']")?.getBoundingClientRect() ?? null);
}

export function zoomAt(action: ZoomAction, el: Element | null, platform: Platform) {
  switch (zoomTarget(el)) {
    case "terminal":
      return zoomTerminal(action, el, platform);
    case "ai":
      return zoomAiText(action, el);
    case "interface":
      return void zoomInterface(action).catch((e) => toast(errorMessage(t, e), "error"));
  }
}

/** Wheel pixels per font step: a mouse notch is about 100, a touchpad pinch many small deltas. */
const WHEEL_STEP = 50;
const WHEEL_IDLE_MS = 300;

export function useZoomKeys(platform: Platform) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = matchZoom(e, platform);
      if (!action) return;
      e.preventDefault();
      e.stopPropagation();
      if (!isEcho(`zoom:${action}`, "key")) zoomAt(action, focusOwner(document.activeElement), platform);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [platform]);
}

/**
 * Ctrl+wheel changes only the font of the terminal under the pointer, as in Windows Terminal, and
 * also while a program reads the mouse there. Attached to each terminal container rather than
 * `window` (and skipped on macOS, which has keys only) so scrolling elsewhere runs without a
 * non-passive wheel listener.
 */
export function useTerminalWheelZoom(container: RefObject<HTMLElement | null>, platform: Platform) {
  useEffect(() => {
    if (platform === "macos") return;
    const el = container.current;
    if (!el) return;
    let wheel = 0;
    let lastWheel = 0;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey || e.metaKey || e.altKey) return;
      const target = e.target instanceof Element ? e.target : e.target instanceof Node ? e.target.parentElement : null;
      if (zoomTarget(target) !== "terminal") return;
      // Before xterm, which would scroll or report it to the program.
      e.preventDefault();
      e.stopPropagation();
      const delta = e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? e.deltaY : e.deltaY * WHEEL_STEP;
      if (e.timeStamp - lastWheel > WHEEL_IDLE_MS || Math.sign(delta) !== Math.sign(wheel)) wheel = 0;
      lastWheel = e.timeStamp;
      wheel += delta;
      if (Math.abs(wheel) < WHEEL_STEP) return;
      const action = wheel < 0 ? "in" : "out";
      wheel = 0;
      zoomTerminal(action, target, platform);
    };
    el.addEventListener("wheel", onWheel, { capture: true, passive: false });
    return () => el.removeEventListener("wheel", onWheel, { capture: true });
  }, [container, platform]);
}
