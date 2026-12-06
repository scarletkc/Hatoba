import { useEffect, useRef, useState } from "react";
import type { AiFilePreview } from "@/ipc/types";
import { aiErrorMessage } from "../actions/context";
import { previewFileCall } from "../actions/fileChanges";

const EDIT_PAUSE_MS = 300;

export interface FilePreviewState {
  preview: AiFilePreview | null;
  /** Run waits for it, so the user approves what they saw. */
  loading: boolean;
  failure: string | null;
}

/** Rust reads the file once per call; `edited` asks again after a pause in typing, against the same read. */
export function useFilePreview(
  slotId: string,
  callId: string,
  edited: string | null,
  enabled: boolean,
): FilePreviewState {
  const [state, setState] = useState<FilePreviewState>({ preview: null, loading: enabled, failure: null });
  const asked = useRef(false);
  useEffect(() => {
    if (!enabled) return;
    let current = true;
    setState((st) => ({ ...st, loading: true }));
    const timer = window.setTimeout(
      () => {
        asked.current = true;
        previewFileCall(slotId, callId, edited).then(
          (preview) => current && setState({ preview, loading: false, failure: null }),
          (e: unknown) => current && setState({ preview: null, loading: false, failure: aiErrorMessage(e) }),
        );
      },
      asked.current ? EDIT_PAUSE_MS : 0,
    );
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [slotId, callId, edited, enabled]);
  return state;
}
