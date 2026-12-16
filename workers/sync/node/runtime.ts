import { timingSafeEqual } from "node:crypto";

// Workers add timingSafeEqual to SubtleCrypto, a non-standard extension that `src/util.ts` uses;
// Node keeps it in node:crypto.
if (!("timingSafeEqual" in crypto.subtle)) {
  const bytes = (value: ArrayBuffer | ArrayBufferView) =>
    ArrayBuffer.isView(value)
      ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
      : new Uint8Array(value);
  Object.defineProperty(crypto.subtle, "timingSafeEqual", {
    value: (a: ArrayBuffer | ArrayBufferView, b: ArrayBuffer | ArrayBufferView) => timingSafeEqual(bytes(a), bytes(b)),
  });
}
