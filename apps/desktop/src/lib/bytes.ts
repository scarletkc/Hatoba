const encoder = new TextEncoder();

/** UTF-8 bytes, as Rust's `len` counts. */
export function byteCount(text: string): number {
  return encoder.encode(text).length;
}
