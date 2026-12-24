import { expect, it } from "vitest";
import { byteCount } from "./bytes";

it("counts UTF-8 bytes", () => {
  expect(byteCount("abc")).toBe(3);
  expect(byteCount("日本")).toBe(6);
  expect(byteCount("😀")).toBe(4);
});
