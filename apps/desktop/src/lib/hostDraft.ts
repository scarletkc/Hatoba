import type { AuthKind, ProxyMode, SerialHostView } from "@/ipc/types";
import type { EnvRow } from "./envVars";

/** What only an SSH host's editor has fields for. */
export interface SshDraft {
  authKind: AuthKind;
  keyId: string | null;
  jumpHostId: string | null;
  env: EnvRow[];
}

/** What only a serial host's editor has fields for. */
export interface SerialDraft {
  serialPort: string;
  baudRate: string;
  dataBits: string;
  parity: SerialHostView["parity"];
  stopBits: string;
  flowControl: SerialHostView["flow_control"];
}

/**
 * A new host's fields, handed to the editor of another protocol. What that one has no field for stays in the draft,
 * so going back brings it back.
 */
export interface HostDraft {
  name: string;
  tags: string[];
  note: string;
  aiNotes: string;
  favorite: boolean;
  address?: string;
  /** The port typed, unless it was the old protocol's default, which the new one replaces with its own. */
  port?: string;
  username?: string;
  /** A password typed for the new host, which it keeps as the form did; never a saved one. */
  password?: string;
  proxyMode?: ProxyMode;
  proxyId?: string | null;
  ssh?: SshDraft;
  serial?: SerialDraft;
}
