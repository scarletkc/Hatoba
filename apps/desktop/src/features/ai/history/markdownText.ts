/** The fence is longer than any run of backticks in `text`, so the text cannot close it. */
export function fenced(text: string, lang = ""): string {
  let longest = 0;
  for (const m of text.matchAll(/`+/g)) longest = Math.max(longest, m[0].length);
  const fence = "`".repeat(Math.max(3, longest + 1));
  return `${fence}${lang}\n${text}\n${fence}`;
}

export function quoted(text: string): string {
  return text
    .split("\n")
    .map((line) => (line ? `> ${line}` : ">"))
    .join("\n");
}

/**
 * A reply cut off inside a code block leaves the block open, and it would take in all that follows.
 * The closing fence keeps the list item or quote of the opening one, or it would open a new block.
 */
export function closedFence(text: string): string {
  let open: { prefix: string; fence: string } | null = null;
  for (const line of text.split("\n")) {
    const m = /^((?:\s|>|[-*+]\s|\d+[.)]\s)*)(`{3,}|~{3,})(.*)$/.exec(line);
    if (!m) continue;
    const [, prefix, fence, rest] = m;
    if (!open) {
      if (fence[0] === "~" || !rest.includes("`")) open = { prefix, fence };
    } else if (fence[0] === open.fence[0] && fence.length >= open.fence.length && !rest.trim()) {
      open = null;
    }
  }
  return open ? `${text}\n${open.prefix.replace(/[^>\s]/g, " ")}${open.fence}` : text;
}
