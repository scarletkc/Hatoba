import { api } from "@/ipc/api";
import { useEdits } from "./edits";
import { closeAuthPrompt, pushAuthPrompt, pushHostKeyPrompt } from "./prompts";
import { quitHeld } from "./quit";
import { routeAuthBanner, routeStateEvent } from "./session";
import { watchTerminalAppearance } from "./theme";
import { useTransfers } from "./transfers";

let started = false;

/**
 * They are wired once at module level (never removed) so a prompt that arrives while the lock screen
 * is up is not lost.
 */
export function startSessionListeners() {
  if (started) return;
  started = true;
  void api.listen("ssh://state", routeStateEvent);
  void api.listen("ssh://hostkey-prompt", pushHostKeyPrompt);
  void api.listen("ssh://auth-prompt", pushAuthPrompt);
  void api.listen("ssh://auth-banner", routeAuthBanner);
  void api.listen("ssh://auth-prompt-closed", closeAuthPrompt);
  void api.listen("transfer://progress", (ev) => useTransfers.getState().handle(ev));
  // Listening first, so no change between the two is lost; any id touched meanwhile wins over the snapshot.
  const seenEdits = new Set<string>();
  let loadingEdits = true;
  void api
    .listen("sftp://edit", (ev) => {
      if (loadingEdits) seenEdits.add(ev.edit_id);
      useEdits.getState().handle(ev);
    })
    .then(() => api.sftp_edit_list())
    .then((list) => {
      loadingEdits = false;
      useEdits.getState().load(list, seenEdits);
      seenEdits.clear();
    })
    .catch(() => {
      loadingEdits = false;
      seenEdits.clear();
    });
  void api.listen("app://quit", ({ conversations }) => quitHeld(conversations));
  watchTerminalAppearance();
}
