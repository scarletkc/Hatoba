import { charCount } from "./ai/instructions";
import { byteCount } from "./bytes";

/*
 * Rust checks the same rules when a host or a port forward is saved (`checked_name_and_address` in
 * apps/desktop/src-tauri/src/commands/hosts.rs).
 */

export const NAME_MAX_CHARS = 128;
const ADDRESS_MAX_BYTES = 255;

export const nameTooLong = (name: string): boolean => charCount(name.trim()) > NAME_MAX_CHARS;

/** An address that is there but can't be a host name or an IP, such as a pasted `10.0.0.5 2222`. */
export const addressInvalid = (address: string): boolean =>
  /\s/.test(address.trim()) || byteCount(address.trim()) > ADDRESS_MAX_BYTES;
