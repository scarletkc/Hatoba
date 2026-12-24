import { describe, expect, it } from "vitest";
import { closedFence, fenced, quoted } from "./markdownText";

describe("fenced blocks", () => {
  it("uses a fence longer than any backtick run in the text", () => {
    expect(fenced("ls -la")).toBe("```\nls -la\n```");
    expect(fenced("{}", "json")).toBe("```json\n{}\n```");
    expect(fenced("a ``` b")).toBe("````\na ``` b\n````");
    expect(fenced("x ````` y")).toBe("``````\nx ````` y\n``````");
  });

  it("quotes every line", () => {
    expect(quoted("a\n\nb")).toBe("> a\n>\n> b");
  });

  it.each([
    ["Run:\n\n```sh\ndf -h", "\n```"],
    ["~~~~\n```\n~~~", "\n~~~~"],
    ["```sh\ndf -h\n```\n\nThen:\n\n```sh", "\n```"],
    ["```markdown\n> ```sh\n> df\n> ```", "\n```"],
  ])("closes the block that %j leaves open", (text, closing) => {
    expect(closedFence(text)).toBe(text + closing);
  });

  it.each([
    "The disk is 4",
    "```sh\ndf -h\n```",
    "````\n```\n````",
    "```df -h``` prints",
    "```markdown\n> ```sh\n> df\n> ```\n```",
    "- ```sh\n  df\n  ```\n\nDone",
    "1. Run:\n   ```sh\n   df",
    "> ```\n> df",
  ])("leaves %j as it is, since nothing after it reads as code", (text) => {
    expect(closedFence(text)).toBe(text);
  });
});
