import { DEFAULT_PREFS } from "@/app/defaultPrefs";
import { formatTarget } from "@/session/quickConnect";
import type { HatobaApi, Unlisten } from "../api";
import type { EventMap } from "../types";
import { createAiMock } from "./ai";
import { createAiExtensionsMock } from "./aiExtensions";
import { createAiMemoryMock } from "./aiMemory";
import { createAiSettingsMock } from "./aiSettings";
import { createAppMock } from "./app";
import { createDashboardMock } from "./dashboard";
import * as D from "./data";
import { createEditsMock } from "./edits";
import { createHostsMock } from "./hosts";
import { createKeysProxiesMock } from "./keysProxies";
import { createLocalMock } from "./local";
import { readStoredPrefs } from "./prefs";
import { createSftpMock } from "./sftp";
import type { MockDeps, MockState } from "./shared";
import { FakeShell } from "./shell";
import { createSnippetsMock } from "./snippets";
import { createSshMock } from "./ssh";
import { createSyncMock } from "./sync";
import { createSerialMock } from "./serial";
import { createTelnetMock } from "./telnet";
import { createVaultMock } from "./vault";
import { passedLocale, VISITOR, visitorPlatform } from "./visitor";
import { version as appVersion } from "../../../package.json";

/**
 * In-browser stand-in for the Rust backend so the UI can be developed and reviewed with the
 * sample data (`pnpm dev`). URL parameters select demo states:
 *   ?state=onboarding | locked | empty      ?sync=none | syncing | offline | conflict | auth |
 *     token | too_large
 *   ?platform=windows | macos | linux       ?update=available | badsig | dropped | offline |
 *     error | upgraded (the first launch after an upgrade) | failed (the one after an install on
 *     quit that failed)
 *   ?manager=scoop | aur | other            (the package manager that installed Hatoba)
 *   ?deploy=fail | waiting | vault | foreign | nosub | accounts | permission | nobundle |
 *     signinwait | signinfail | nobrowser | expired | expiredrun
 *   ?star=due                               ?usage=due
 *   ?worker=available | required | custom | app   ?selfhost=on
 *   ?ssh=timeout | refused | dns | unreachable | auth_failed | disconnected |
 *     proxy_unreachable | proxy_auth | proxy
 *   ?launch=<command line>                  ?cli=offpath | access | outdated
 *   ?close=prompt                           ?hello=off   ?pin=on | persist
 *   ?edit=conflict | fail | held            (see `createEditsMock`)
 *   ?biometric=unavailable | stale | cancelled   (how Windows Hello or Touch ID fails)
 *   ?lang=en | zh-CN | zh-TW | ja
 * Quick connect asks to trust a new host key once per address, then for the password (anything
 * but "wrong" is accepted); targets whose address contains "timeout" fail with a timeout.
 * Connecting to staging-web-02 always fails with a timeout; with `?ssh`, every host fails with
 * that SSH error kind (`?ssh=fail` or another value: a timeout), so the error card shows.
 * Without `?update`, the update check finds no release, as GitHub does before the first one.
 * `available`, `badsig`, `dropped` and `failed` find v0.2.0. Installing it downloads for a few seconds
 * and then stays at "installing", where the real app closes; `badsig` fails the signature
 * check and `dropped` loses the connection partway through the download. With `?manager`, the
 * About page leaves updates to that package manager. The in-app deployment accepts any API
 * token of 20 or more characters. `?launch` is what followed `hatoba` on the command line,
 * which the window takes once it is unlocked, e.g. `?launch=root@db` or `?launch=ssh -p 2222
 * deploy@10.0.0.5`. The `hatoba` command starts off; with `?cli=offpath`, its folder is not on
 * the PATH, as on Linux before the next sign-in. With `?platform=macos`, the page draws the
 * traffic lights where the native window has them. With `?star=due`, the star prompt's day has
 * passed, so it shows after the first connection. With `?usage=due`, the notice about the usage
 * statistics shows. With `?close=prompt`, the window's close button asks whether to minimize to the tray, once the window listens for it; with `?ai=running`
 * too, it names the conversation that quitting would interrupt. Exit in the app menu asks about
 * such conversations and about edited files, and then does nothing. With `?pin`, a
 * PIN is set: `on` works until the app restarts, `persist` after one too. The mock's PIN is
 * 1234 until another is set; five wrong ones in a row turn it off until an unlock with the
 * master password. `?worker` shows a Worker update notice (§6.7, Upgrades): `available` on a
 * Worker the app deployed, `required` on one deployed another way (sync paused), `custom` on a
 * custom domain, and `app` for a Worker that needs a newer Hatoba. `?selfhost=on` makes sync use a
 * self-hosted server instead, also with `?worker`, whose notices then link to the guide;
 * connecting to an address outside workers.dev does the same. "Update Worker" honours
 * `?deploy=fail`, `waiting`, `permission`, `nobundle`, and `accounts`, and also `missing`,
 * `novault`, `newer`, and `foreign` for the review. The sign-in to Cloudflare comes back after 1.5
 * seconds: `?deploy=signinwait` leaves it waiting, `nobrowser` too as if no browser opened, `signinfail`
 * fails it, `expired` makes the
 * review find the sign-in expired until "Sign in again", and `expiredrun` ends it at the upload
 * step, for the run and for Remove alike. `?lang` sets the language pref and the
 * language of the sample data until the page reloads. Built with `--mode demo`, it is the
 * website's demo instead (see `VISITOR`), where the parameters still work. Nothing here is
 * secure; it never runs inside the Tauri app.
 */
export function createMockApi(): HatobaApi {
  const q = new URLSearchParams(location.search);
  const platformParam = q.get("platform");
  const platform =
    platformParam === "macos" || platformParam === "linux" || platformParam === "windows"
      ? platformParam
      : VISITOR
        ? visitorPlatform()
        : "windows";
  const demo = q.get("state");
  const syncDemo = q.get("sync");
  const updateDemo = q.get("update");
  const managerParam = q.get("manager");
  const packageManager =
    managerParam === "scoop" || managerParam === "aur" || managerParam === "other" ? managerParam : null;
  const deployDemo = q.get("deploy");
  const sshDemo = q.get("ssh");
  const workerDemo = q.get("worker");
  const selfHostDemo = q.get("selfhost") === "on";
  let closeDemo = q.get("close") === "prompt";
  const version = VISITOR ? appVersion : "0.1.0-dev";

  const state: MockState = {
    hosts: demo === "empty" ? [] : D.HOSTS.map((h) => ({ ...h })),
    telnetHosts: demo === "empty" || VISITOR ? [] : D.TELNET_HOSTS.map((h) => ({ ...h })),
    serialHosts: demo === "empty" || VISITOR ? [] : D.SERIAL_HOSTS.map((h) => ({ ...h })),
    groups: demo === "empty" ? [] : D.GROUPS.map((g) => ({ ...g })),
    keys: demo === "empty" ? [] : D.KEYS.map((k) => ({ ...k })),
    knownHosts: demo === "empty" ? [] : D.KNOWN_HOSTS.map((k) => ({ ...k })),
    proxies: demo === "empty" ? [] : D.PROXIES.map((p) => ({ ...p })),
    snippets: demo === "empty" ? [] : D.SNIPPETS.map((x) => ({ ...x })),
    passwords: new Map(),
    // The demo keeps prefs only until the page reloads, so a reload starts it over.
    prefs: VISITOR
      ? { ...DEFAULT_PREFS, ai_panel_open: true }
      : readStoredPrefs(() => localStorage.getItem("hatoba.mock.prefs")),
  };
  const lang = passedLocale();
  if (lang) state.prefs = { ...state.prefs, language: lang };
  // Hidden unless asked for: the notice would lie over every page in the lower right corner.
  state.prefs = { ...state.prefs, usage_notice_seen: VISITOR || q.get("usage") !== "due" };
  const storePrefs = () => {
    if (!VISITOR) localStorage.setItem("hatoba.mock.prefs", JSON.stringify(state.prefs));
  };

  const listeners = new Map<string, Set<(p: unknown) => void>>();
  const shells = new Map<string, FakeShell>();
  let seq = 0;

  function emit<K extends keyof EventMap>(event: K, payload: EventMap[K]) {
    listeners.get(event)?.forEach((h) => h(payload));
  }

  const id = (p: string) => `${p}-${Date.now().toString(36)}-${(++seq).toString(36)}`;

  const { startTransfer, ...sftpApi } = createSftpMock({ emit, id });
  const { unlock: unlockEdits, editing, ...edits } = createEditsMock(emit, startTransfer, q.get("edit"));

  const {
    kind: syncKind,
    touch,
    resetOff,
    resetRestored,
    ...syncApi
  } = createSyncMock({
    state,
    emit,
    id,
    demo,
    syncDemo,
    deployDemo,
    workerDemo,
    selfHostDemo,
  });
  let dashboardStopAll = () => {};
  const { unlocked, needUnlocked, ...vaultApi } = createVaultMock({
    state,
    q,
    demo,
    syncKind,
    resetSyncOff: resetOff,
    resetSyncRestored: resetRestored,
    onUnlock: unlockEdits,
    onLock: () => dashboardStopAll(),
    emit,
  });
  const dashboard = createDashboardMock({
    hosts: () => state.hosts,
    unlocked,
  });
  dashboardStopAll = dashboard.stopAll;

  const { onHostDeleted, ...sshApi } = createSshMock({
    state,
    emit,
    needUnlocked,
    id,
    touch,
    shells,
    q,
    demo,
    sshDemo,
  });
  const { placeNewHost, ...hostsApi } = createHostsMock({
    state,
    needUnlocked,
    id,
    touch,
    platform,
    onHostDeleted,
  });
  const localApi = createLocalMock({ emit, needUnlocked, id, platform, shells, q });
  const appApi = createAppMock({
    state,
    needUnlocked,
    touch,
    storePrefs,
    q,
    platform,
    version,
    packageManager,
    updateDemo,
  });

  const deps: MockDeps = { state, emit, needUnlocked, id, touch, placeNewHost, storePrefs };
  const keysProxiesApi = createKeysProxiesMock(deps);
  const telnetApi = createTelnetMock(deps);
  const serialApi = createSerialMock(deps);

  const aiSettings = createAiSettingsMock();
  const aiExtensions = createAiExtensionsMock((event, payload) => emit(event, payload), {
    version,
    builtinEnabled: async () => (await aiSettings.ai_settings_get()).builtin_skill_enabled,
  });
  const { memory_tool, ...aiMemory } = createAiMemoryMock();
  const { unfinished, ...aiApi } = createAiMock({
    providers: aiSettings.ai_providers_list,
    settings: aiSettings.ai_settings_get,
    hosts: async () => state.hosts,
    sessionServer: (sid) => {
      const shell = shells.get(sid);
      return shell?.host ? formatTarget(shell.host) : shell ? "local" : null;
    },
    mcp: {
      servers: aiExtensions.mcp_servers_list,
      status: aiExtensions.mcp_server_status,
      start: aiExtensions.mcp_server_start,
      toolInfo: aiExtensions.mcp_tool_info,
    },
    skills: aiExtensions.ai_skill_commands,
    memory: memory_tool,
  });
  // Loaded only for the demo: it reaches into the app's stores, which the mock's tests leave out.
  if (VISITOR) void import("./visitorStart").then((m) => m.startVisitor());
  return {
    ...aiSettings,
    ...aiExtensions,
    ...aiMemory,
    ...aiApi,
    ...vaultApi,
    ...syncApi,
    ...keysProxiesApi,
    ...createSnippetsMock(deps),
    ...telnetApi,
    ...serialApi,
    ...appApi,
    app_quit: async () => {
      const conversations = unfinished();
      if (editing() || conversations.length > 0) emit("app://quit", { conversations });
    },
    app_quit_confirmed: async () => {},
    ...hostsApi,
    workspace_snapshot: async () => {
      const [hosts, telnet_hosts, serial_hosts, groups, tags, keys, proxies] = await Promise.all([
        hostsApi.hosts_list(),
        telnetApi.telnet_hosts_list(),
        serialApi.serial_hosts_list(),
        hostsApi.groups_list(),
        hostsApi.tags_list(),
        keysProxiesApi.keys_list(),
        keysProxiesApi.proxies_list(),
      ]);
      const snippets = [...state.snippets].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
      return { hosts, telnet_hosts, serial_hosts, groups, tags, keys, proxies, snippets };
    },
    ...dashboard,
    ...sshApi,
    ...localApi,
    ...sftpApi,
    ...edits,
    terminal_ack: async () => {},
    listen: async (event, handler): Promise<Unlisten> => {
      let set = listeners.get(event);
      if (!set) listeners.set(event, (set = new Set()));
      const h = handler as (p: unknown) => void;
      set.add(h);
      if (event === "window://close-prompt" && closeDemo) {
        closeDemo = false;
        setTimeout(() => emit("window://close-prompt", { conversations: unfinished() }), 500);
      }
      return () => set.delete(h);
    },
  };
}
