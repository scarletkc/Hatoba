/**
 * DTOs never carry secrets, only metadata such as `has_password`. A saved secret the user asks to see
 * arrives alone, from a command such as `host_show_password` (§3.2, §10.1).
 *
 * Timestamps are Unix epoch milliseconds.
 */
import type {
  AppInfo as RustAppInfo,
  AppMenuEvent,
  AuthBanner,
  AuthPrompt,
  AuthPromptClosed,
  CliActivityEvent,
  ClosePromptEvent,
  ConnectionsEvent,
  ForwardsLostEvent,
  HostKeyPrompt,
  HostView,
  LaunchEvent,
  McpServerStatus,
  NotificationTarget,
  QuitEvent,
  RemoteEditEvent,
  SerialHostView,
  SessionStateEvent,
  SyncStatus,
  TelnetHostView,
  TransferProgressEvent,
  TrayUpdateEvent,
  VaultChangedEvent,
  VaultLockedEvent,
  WindowChromeEvent,
  ZoomView,
} from "./bindings";

export type * from "./bindings";

/** `web` stands in for the platform until `app_info` answers; Rust never sends it. */
export type AppInfo = Omit<RustAppInfo, "platform"> & { platform: RustAppInfo["platform"] | "web" };

/** Hosts as the host list holds them. Only an SSH host has an `auth_kind` and only a serial host a `baud_rate`. */
export type ListedTelnetHost = TelnetHostView & { auth_kind?: never; baud_rate?: never };
export type ListedSerialHost = SerialHostView & { auth_kind?: never };

export type AnyHostView = HostView | ListedTelnetHost | ListedSerialHost;

export function isSshHost(host: AnyHostView): host is HostView {
  return host.auth_kind !== undefined;
}

export function isSerialHost(host: AnyHostView): host is ListedSerialHost {
  return "baud_rate" in host;
}

export function isTelnetHost(host: AnyHostView): host is ListedTelnetHost {
  return !isSshHost(host) && !isSerialHost(host);
}

/**
 * Terminal output arrives on a per-session Tauri Channel as raw bytes (ArrayBuffer). Byte 0 is
 * the frame tag: 0 = data, 1 = closed (the `ssh://state` event says why), 2 = error (UTF-8
 * message follows).
 */
export const FRAME_DATA = 0;
export const FRAME_CLOSED = 1;
export const FRAME_ERROR = 2;
/** The backend session id, sent before connecting, so a tab can answer its prompts if it closes. */
export const FRAME_SESSION = 3;
/** Output an SSH shell dropped because the tab fell behind: the number of bytes, in decimal. */
export const FRAME_SKIPPED = 4;

export interface EventMap {
  "vault://locked": VaultLockedEvent;
  "sync://status": SyncStatus;
  /** The vault's items changed, here or by a sync round. The status alone says nothing about them. */
  "vault://changed": VaultChangedEvent;
  "ssh://hostkey-prompt": HostKeyPrompt;
  "ssh://auth-prompt": AuthPrompt;
  "ssh://auth-banner": AuthBanner;
  "ssh://auth-prompt-closed": AuthPromptClosed;
  "ssh://state": SessionStateEvent;
  "transfer://progress": TransferProgressEvent;
  "sftp://edit": RemoteEditEvent;
  "ssh://connections": ConnectionsEvent;
  "ssh://forwards-lost": ForwardsLostEvent;
  "ai://mcp-status": McpServerStatus;
  "window://chrome": WindowChromeEvent;
  "window://zoom": ZoomView;
  /** Another launch handed its command line to this window; `launch_take` returns it. */
  "app://launch": LaunchEvent;
  "window://close-prompt": ClosePromptEvent;
  /** Hatoba was asked to quit, and waits for `app_quit_confirmed`. */
  "app://quit": QuitEvent;
  "app://notification-click": NotificationTarget;
  "tray://update": TrayUpdateEvent;
  "app-menu://action": AppMenuEvent;
  "cli://activity": CliActivityEvent;
}
