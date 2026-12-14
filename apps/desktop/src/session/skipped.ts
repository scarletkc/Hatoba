import { formatBytes, t } from "@/i18n";

const encoder = new TextEncoder();

/**
 * What a tab writes where an SSH shell dropped output. CAN ends a sequence or string that the drop
 * cut in xterm's parser, and, written as bytes, a character that xterm's UTF-8 decoder holds part
 * of. Rust starts the output after it where the parser is back in its ground state.
 */
export function skippedNotice(bytes: number): Uint8Array {
  const line = t("terminal.outputSkipped", { size: formatBytes(bytes) });
  return encoder.encode(`\x18\x1b[0m\r\n\x1b[90m── ${line} ──\x1b[0m\r\n`);
}
