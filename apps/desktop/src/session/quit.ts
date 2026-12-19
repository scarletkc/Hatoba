import { create } from "zustand";
import { useApp } from "@/app/store";
import { api } from "@/ipc/api";
import { endAllEdits, settleUnsent, useUnsentAsk } from "./edits";

interface QuitAsk {
  /** The window's close button asks, which can minimize to the tray instead. */
  tray: boolean;
  /** The conversations whose work quitting interrupts. */
  conversations: string[];
}

export const useQuitAsk = create<{ pending: QuitAsk | null }>(() => ({ pending: null }));

/** The lock stops the assistant, and no conversation's title may show over the lock screen. */
const unlessLocked = (conversations: string[]) => (useApp.getState().phase === "unlocked" ? conversations : []);

useApp.subscribe(({ phase }) => {
  const { pending } = useQuitAsk.getState();
  if (phase === "unlocked" || !pending?.conversations.length) return;
  useQuitAsk.setState({ pending: pending.tray ? { tray: true, conversations: [] } : null });
});

/** Only the newest question shows, so it also replaces the one about saves that did not upload. */
function ask(pending: QuitAsk) {
  useUnsentAsk.getState().pending?.resolve(null);
  useQuitAsk.setState({ pending });
}

export function askTrayOrQuit(conversations: string[]) {
  ask({ tray: true, conversations: unlessLocked(conversations) });
}

export function stopAsking() {
  useQuitAsk.setState({ pending: null });
}

/** Hatoba stays open until this ends in `quitAnyway`. */
export function quitHeld(conversations: string[]) {
  const unfinished = unlessLocked(conversations);
  if (unfinished.length > 0) ask({ tray: false, conversations: unfinished });
  else void quitAnyway();
}

/**
 * Quits whatever the assistant is doing. Saves that did not upload are asked about last, since that
 * answer already uploads or discards them.
 */
export async function quitAnyway() {
  stopAsking();
  if (await endAllEdits()) await api.app_quit_confirmed();
}

/**
 * Before an update installs, which closes Hatoba too. False calls the update off, also while a question
 * names the assistant's work, which installing would interrupt before the user answers.
 */
export async function settleForUpdate(): Promise<boolean> {
  const asking = () => !!useQuitAsk.getState().pending?.conversations.length;
  return !asking() && (await settleUnsent("update")) && !asking();
}
