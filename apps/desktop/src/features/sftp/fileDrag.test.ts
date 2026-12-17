import { describe, expect, it } from "vitest";
import { canMoveInto } from "./fileDrag";

describe("canMoveInto", () => {
  it("takes files into another folder, but not into one of them, a folder inside it, or where they are", () => {
    expect(canMoveInto(["/srv/a.log", "/srv/web"], "/srv/api", "/srv")).toBe(true);
    expect(canMoveInto(["/srv/a.log"], "/", "/srv")).toBe(true);
    expect(canMoveInto(["/srv/a.log"], "/srv", "/srv")).toBe(false);
    expect(canMoveInto(["/srv/web"], "/srv/web", "/srv")).toBe(false);
    expect(canMoveInto(["/srv/web"], "/srv/web/static", "/srv")).toBe(false);
    expect(canMoveInto(["/srv/web"], "/srv/website", "/srv")).toBe(true);
  });
});
