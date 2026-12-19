import type { AnyHostView } from "@/ipc/types";
import { formatHost } from "@/session/serial";
import type { ShellDialect } from "../rules/commandRules";

export interface HostInfo {
  name: string;
  target: string;
  local?: boolean;
  dialect?: ShellDialect;
}

export function hostInfo(host: AnyHostView | undefined): HostInfo | null {
  if (!host) return null;
  return { name: host.name, target: formatHost(host) };
}
