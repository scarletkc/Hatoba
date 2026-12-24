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
    ["1. Run:\n   ```sh\n   df", "\n   ```"],
    ["- ```sh\n  df", "\n  ```"],
    ["> ```\n> df", "\n> ```"],
    ["```sh\ndf -h\n```\n\nThen:\n\n```sh", "\n```"],
  ])("closes the block that %j leaves open", (text, closing) => {
    expect(closedFence(text)).toBe(text + closing);
  });

  it.each([
    "The disk is 4",
    "```sh\ndf -h\n```",
    "- ```sh\n  df\n  ```\n\nDone",
    "````\n```\n````",
    "```df -h``` prints",
  ])("leaves %j as it is", (text) => {
    expect(closedFence(text)).toBe(text);
  });
});
