// @vitest-environment node
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { describe, expect, it } from "vitest";
import { keepWoff2Sources } from "../../vite.config";

const require = createRequire(import.meta.url);
const uiRoot = [require.resolve("@hatoba/ui")];

function phosphorFontFace(specifier: string): { src: string; block: string } {
  const css = readFileSync(require.resolve(specifier, { paths: uiRoot }), "utf8");
  const block = css.match(/@font-face\s*\{[^}]+\}/)?.[0];
  expect(block, specifier).toBeDefined();
  const src = block!.match(/\bsrc\s*:\s*([^;]+);/i)?.[1];
  expect(src, specifier).toBeDefined();
  return { src: src!, block: block! };
}

describe("keepWoff2Sources", () => {
  it("keeps only the woff2 source in bundled Phosphor stylesheets and leaves font-display: block intact", () => {
    for (const [specifier, file] of [
      ["@phosphor-icons/web/regular", "Phosphor.woff2"],
      ["@phosphor-icons/web/fill", "Phosphor-Fill.woff2"],
    ] as const) {
      const { src, block } = phosphorFontFace(specifier);
      expect(block).toMatch(/font-display\s*:\s*block\s*;/);
      expect(keepWoff2Sources(src)).toBe(`url("./${file}") format("woff2")`);
    }
  });

  it("preserves local() entries, handles commas inside data URIs, and supports unquoted/url-only woff2", () => {
    expect(
      keepWoff2Sources(
        'local("Icons"), url("data:font/woff2;base64,AAA,BBB") format("woff2"), url("./Icons.ttf") format("truetype")',
      ),
    ).toBe('local("Icons"), url("data:font/woff2;base64,AAA,BBB") format("woff2")');

    expect(keepWoff2Sources('url("./Icons.woff2?v=2#frag"), url("./Icons.woff") format("woff")')).toBe(
      'url("./Icons.woff2?v=2#frag")',
    );

    expect(keepWoff2Sources("url(./Icons.woff2) format(woff2), url(./Icons.svg#Icons) format(svg)")).toBe(
      "url(./Icons.woff2) format(woff2)",
    );
  });

  it("leaves @font-face sources untouched when no woff2 source is present", () => {
    const legacy = 'url("./Legacy.ttf") format("truetype"), url("./Legacy.woff") format("woff")';
    expect(keepWoff2Sources(legacy)).toBe(legacy);
  });
});
