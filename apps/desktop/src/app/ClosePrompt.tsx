import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Button, Callout, Checkbox, Dialog, DialogList } from "@hatoba/ui";
import { conversationTitle, useAi } from "@/features/ai/store";
import { translate, useT } from "@/i18n";
import { api } from "@/ipc/api";
import { useBackendEvent } from "@/ipc/useBackendEvent";
import { askTrayOrQuit, quitAnyway, quitHeld, stopAsking, useQuitAsk } from "@/session/quit";
import { useApp } from "./store";
import { offerInstall, useUpdateLabel, useUpdateRunning } from "./update";

/** Before Hatoba closes: the close button's choice, and whether to quit while the AI assistant works. */
export function ClosePrompt() {
  const ask = useQuitAsk((st) => st.pending);
  useBackendEvent("window://close-prompt", ({ conversations }) => askTrayOrQuit(conversations));
  useBackendEvent("app://quit", ({ conversations }) => quitHeld(conversations));
  if (!ask) return null;
  return ask.tray ? <TrayDialog conversations={ask.conversations} /> : <QuitDialog conversations={ask.conversations} />;
}

function TrayDialog({ conversations }: { conversations: string[] }) {
  const t = useT();
  const [remember, setRemember] = useState(false);
  const n = conversations.length;
  const choose = async (action: "tray" | "quit") => {
    stopAsking();
    if (remember) {
      const { prefs, setPrefs } = useApp.getState();
      await setPrefs({ ...prefs, close_action: action }).catch(() => {});
    }
    // Already told what quitting interrupts, the user is not asked about it a second time.
    const quit = n > 0 ? quitAnyway : api.app_quit;
    await (action === "tray" ? api.window_hide_to_tray() : quit()).catch(() => {});
  };
  return (
    <Dialog
      title={t("close.title")}
      body={t("close.body")}
      whileLocked
      onClose={stopAsking}
      actions={
        <>
          <Button onClick={stopAsking}>{t("btn.cancel")}</Button>
          <Button onClick={() => void choose("quit")}>{t("close.quit")}</Button>
          <Button variant="primary" autoFocus onClick={() => void choose("tray")}>
            {t("close.tray")}
          </Button>
        </>
      }
    >
      {n > 0 && (
        <div style={{ marginTop: 14 }}>
          <Callout icon="sparkle" title={t("quit.title")}>
            {t("quit.body", { n })}
            <Conversations ids={conversations} plain />
          </Callout>
        </div>
      )}
      <div style={{ marginTop: 14 }}>
        <Checkbox checked={remember} onChange={setRemember}>
          {t("close.remember")}
        </Checkbox>
      </div>
    </Dialog>
  );
}

function QuitDialog({ conversations }: { conversations: string[] }) {
  const t = useT();
  return (
    <Dialog
      icon="sparkle"
      title={t("quit.title")}
      body={t("quit.body", { n: conversations.length })}
      onClose={stopAsking}
      actions={
        <>
          <Button variant="primary" autoFocus onClick={stopAsking}>
            {t("btn.cancel")}
          </Button>
          <Button onClick={() => void quitAnyway().catch(() => {})}>{t("quit.confirm")}</Button>
        </>
      }
    >
      <Conversations ids={conversations} />
    </Dialog>
  );
}

function Conversations({ ids, plain }: { ids: string[]; plain?: boolean }) {
  const t = useT();
  const titles = useAi(useShallow((st) => ids.map((id) => conversationTitle(st, id))));
  const untitled = titles.some((title) => !title);
  // Only History knows a conversation whose turn started before the page reloaded.
  useEffect(() => {
    if (untitled) void import("@/features/ai/actions/conversations").then((ai) => ai.loadHistory());
  }, [untitled]);
  return <DialogList plain={plain} items={ids.map((id, i) => ({ id, name: titles[i] || t("ai.untitled") }))} />;
}

export function useTrayMenu() {
  const locale = useT().locale;
  const unlocked = useApp((st) => st.phase === "unlocked");
  const appearance = useApp((st) => st.prefs.appearance);
  const update = useUpdateLabel();
  const updating = useUpdateRunning();
  useEffect(() => {
    const label = (key: "tray.open" | "tray.lock" | "tray.quit") => translate(locale, key);
    api
      .tray_set_menu({
        open: label("tray.open"),
        lock: label("tray.lock"),
        quit: label("tray.quit"),
        can_lock: unlocked,
        update,
        can_update: unlocked && !updating,
        forwards: translate(locale, "terminal.fwd"),
        copy_address: translate(locale, "hosts.menu.copyAddress"),
        stop_forward: translate(locale, "terminal.fwd.stop"),
        on_server: translate(locale, "terminal.fwd.onServer", { addr: "{addr}" }),
        socks_proxy: translate(locale, "terminal.fwd.socks"),
        appearance,
      })
      .catch(() => {});
  }, [locale, unlocked, update, updating, appearance]);

  // The backend has already brought the window back.
  useBackendEvent("tray://update", () => void offerInstall());
}
