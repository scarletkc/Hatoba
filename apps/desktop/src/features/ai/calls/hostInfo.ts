import { formatTelnetTarget } from "@/session/quickConnect";
import { isTelnetHost, type AnyHostView } from "@/ipc/types";
import type { ShellDialect } from "../rules/commandRules";

export interface HostInfo {
  name: string;
  target: string;
  local?: boolean;
  dialect?: ShellDialect;
}

export function hostInfo(host: AnyHostView | undefined): HostInfo | null {
  if (!host) return null;
  return {
    name: host.name,
    target: isTelnetHost(host) ? `telnet ${formatTelnetTarget(host)}` : `${host.username}@${host.address}:${host.port}`,
  };
}
