import { describe, expect, it } from "vitest";
import { baseName, dateStamp, safeFileName, timeStamp } from "./fileName";

it("takes a path's last part, whichever slashes it has", () => {
  expect(baseName("C:\\Users\\kc\\notes.txt")).toBe("notes.txt");
  expect(baseName("/home/kc/notes.txt")).toBe("notes.txt");
  expect(baseName("/var/log/")).toBe("log");
  expect(baseName("/")).toBe("/");
});

describe("safeFileName", () => {
  it("drops characters file systems refuse", () => {
    expect(safeFileName('nginx: 502 / "upstream"?', "conversation")).toBe("nginx 502 upstream");
    expect(safeFileName("  ...  ", "conversation")).toBe("conversation");
    expect(safeFileName("trailing dots...", "c")).toBe("trailing dots");
    expect(safeFileName("排查 prod-api 上的 nginx 502", "对话")).toBe("排查 prod-api 上的 nginx 502");
  });
});

describe("stamps", () => {
  it("pads the local date and time", () => {
    const d = new Date(2026, 0, 5, 9, 7);
    expect(dateStamp(d)).toBe("2026-01-05");
    expect(timeStamp(d)).toBe("0907");
  });
});
