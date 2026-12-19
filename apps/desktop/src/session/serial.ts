import { isSerialHost, isSshHost, type AnyHostView, type SerialHostView } from "@/ipc/types";
import { formatTarget, formatTelnetTarget } from "./quickConnect";

/** The usual rates, slowest first. Any other can be typed. */
export const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

const PARITY_LETTER: Record<SerialHostView["parity"], string> = { none: "N", odd: "O", even: "E" };

type SerialTarget = Pick<SerialHostView, "serial_port" | "baud_rate" | "data_bits" | "parity" | "stop_bits">;

/** The line settings as they are usually written, such as `9600 8N1`. */
export function formatLineSettings(h: Omit<SerialTarget, "serial_port">): string {
  return `${h.baud_rate} ${h.data_bits}${PARITY_LETTER[h.parity]}${h.stop_bits}`;
}

/** `COM3 · 9600 8N1`, without the port while this device has none for the host. */
export function formatSerialTarget(h: SerialTarget): string {
  return h.serial_port ? `${h.serial_port} · ${formatLineSettings(h)}` : formatLineSettings(h);
}

/** Where a saved host is, as the status bar and the cards show it. */
export function formatHost(host: AnyHostView): string {
  if (isSshHost(host)) return formatTarget(host);
  return isSerialHost(host) ? formatSerialTarget(host) : `telnet ${formatTelnetTarget(host)}`;
}
