import type { HostView, SerialHostView, TelnetHostView } from "@/ipc/types";
import {
  parseQuickConnect,
  parseTelnet,
  savedHostFor,
  savedTelnetHostFor,
  type TelnetTarget,
  type TypedTarget,
} from "@/session/quickConnect";

export type LaunchAction =
  | { kind: "host"; hostId: string }
  | { kind: "target"; target: TypedTarget }
  | { kind: "telnet"; target: TelnetTarget }
  | { kind: "search"; text: string }
  | null;

const SSH_SYNTAX = /@|:\/\/|(^|\s)-/;
const TELNET_SYNTAX = /^telnet(\s|:\/\/|$)/i;

export function launchAction(
  args: string[],
  hosts: HostView[],
  telnetHosts: TelnetHostView[],
  serialHosts: SerialHostView[],
): LaunchAction {
  const text = args.join(" ").trim();
  if (!text) return null;
  const named = [...hosts, ...telnetHosts, ...serialHosts].filter(
    (h) => h.name.trim().toLowerCase() === text.toLowerCase(),
  );
  if (named.length === 1) return { kind: "host", hostId: named[0].id };
  if (named.length > 1) return { kind: "search", text };
  if (TELNET_SYNTAX.test(text)) {
    const telnet = parseTelnet(text);
    if (!telnet?.ok) return { kind: "search", text };
    const saved = savedTelnetHostFor(telnetHosts, telnet.target);
    return saved ? { kind: "host", hostId: saved.id } : { kind: "telnet", target: telnet.target };
  }
  const command = /^ssh(\s|$)/i.test(text) ? text : `ssh ${text}`;
  const parsed = parseQuickConnect(command);
  if (parsed?.ok) {
    const saved = savedHostFor(hosts, parsed.target);
    return saved ? { kind: "host", hostId: saved.id } : { kind: "target", target: parsed.target };
  }
  return { kind: "search", text: parsed && (command === text || SSH_SYNTAX.test(text)) ? command : text };
}
