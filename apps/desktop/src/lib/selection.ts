export interface PickKeys {
  range: boolean;
  add: boolean;
}

export const ALONE: PickKeys = { range: false, add: false };

/**
 * The selection after a click on `id`, which comes last as the focused row. Selected ids that `ids`
 * doesn't list drop out, as rows that are only ever selected alone do.
 */
export function nextSelection(
  ids: readonly string[],
  selected: readonly string[],
  anchor: string | null,
  id: string,
  keys: PickKeys,
): string[] {
  if (!keys.range && !keys.add) return [id];
  const listed = new Set(ids);
  const kept = keys.add ? selected.filter((x) => listed.has(x) && x !== id) : [];
  if (!keys.range) return selected.includes(id) ? kept : [...kept, id];
  const from = anchor !== null && listed.has(anchor) ? ids.indexOf(anchor) : ids.indexOf(id);
  const to = ids.indexOf(id);
  const range = ids.slice(Math.min(from, to), Math.max(from, to) + 1).filter((x) => x !== id);
  const inRange = new Set(range);
  return [...kept.filter((x) => !inRange.has(x)), ...range, id];
}
