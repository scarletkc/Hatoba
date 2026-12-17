import { describe, expect, it } from "vitest";
import { boxSelection, clipBox, inBox, type Place } from "./listPointer";

const at = (id: string, left: number, top: number, width = 100, height = 40): Place => ({
  id,
  left,
  top,
  right: left + width,
  bottom: top + height,
});

// Two rows of cards, 100 wide with a gap of 10, the second row with one card.
const cards = [at("a", 0, 0), at("b", 110, 0), at("c", 220, 0), at("d", 0, 50)];

describe("a selection box", () => {
  it("selects the rows it touches", () => {
    expect(inBox(cards, { left: 90, top: 30, right: 120, bottom: 60 })).toEqual(["a", "b", "d"]);
    expect(inBox(cards, { left: 101, top: 41, right: 109, bottom: 49 })).toEqual([]);
  });

  it("replaces, adds to, or switches the selection", () => {
    expect(boxSelection(["a", "b"], ["b", "c"], "replace")).toEqual(["b", "c"]);
    expect(boxSelection(["a", "b"], ["b", "c"], "add")).toEqual(["a", "b", "c"]);
    expect(boxSelection(["a", "b"], ["b", "c"], "toggle")).toEqual(["a", "c"]);
  });

  it("is drawn only where the list shows", () => {
    const shown = { left: 0, top: 30, right: 400, bottom: 300 };
    expect(clipBox({ left: -20, top: -50, right: 500, bottom: 900 }, shown)).toEqual(shown);
    const inside = { left: 10, top: 40, right: 50, bottom: 60 };
    expect(clipBox(inside, shown)).toEqual(inside);
    expect(clipBox({ left: 10, top: -50, right: 50, bottom: 60 }, shown)).toEqual({ ...inside, top: 30 });
    expect(clipBox({ left: 10, top: 0, right: 50, bottom: 30 }, shown)).toBeNull();
  });
});
