import { describe, expect, it } from "vitest";
import { ALONE, nextSelection } from "./selection";

const ids = ["a", "b", "c", "d", "e"];

describe("nextSelection", () => {
  it("selects a row alone without modifier keys", () => {
    expect(nextSelection(ids, ["a", "b"], "a", "d", ALONE)).toEqual(["d"]);
  });

  it("adds a row with Ctrl, or takes it out again", () => {
    expect(nextSelection(ids, ["b"], "b", "d", { range: false, add: true })).toEqual(["b", "d"]);
    expect(nextSelection(ids, ["b", "d"], "d", "b", { range: false, add: true })).toEqual(["d"]);
    expect(nextSelection(ids, ["b"], "b", "b", { range: false, add: true })).toEqual([]);
  });

  it("selects the rows from the anchor with Shift, the one clicked last", () => {
    expect(nextSelection(ids, ["b"], "b", "d", { range: true, add: false })).toEqual(["b", "c", "d"]);
    expect(nextSelection(ids, ["d"], "d", "b", { range: true, add: false })).toEqual(["c", "d", "b"]);
    expect(nextSelection(ids, ["b", "c", "d", "e"], "b", "c", { range: true, add: false })).toEqual(["b", "c"]);
  });

  it("adds the range to the selection with Ctrl+Shift", () => {
    expect(nextSelection(ids, ["a", "d"], "d", "e", { range: true, add: true })).toEqual(["a", "d", "e"]);
  });

  it("selects only the row clicked when the anchor is not listed", () => {
    expect(nextSelection(ids, [], "gone", "c", { range: true, add: false })).toEqual(["c"]);
  });

  it("drops rows that are not listed when several are picked", () => {
    expect(nextSelection(ids, ["quick:typed"], "quick:typed", "b", { range: false, add: true })).toEqual(["b"]);
  });
});
