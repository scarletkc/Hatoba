import { fromMarkdown } from "mdast-util-from-markdown";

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
 * A block in a list item or a quote ends with it, so only one at the top level needs closing.
 */
export function closedFence(text: string): string {
  const last = fromMarkdown(`${text}\n\nx`).children.at(-1);
  if (last?.type !== "code") return text;
  const fence = /^(`+|~+)/.exec(text.slice(last.position?.start.offset))?.[0];
  return fence ? `${text}\n${fence}` : text;
}
