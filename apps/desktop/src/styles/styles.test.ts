import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * Screens take their colors, text sizes, radii and gaps from the tokens, so the same role looks the
 * same everywhere (docs/design.md). A raw color or px value in a stylesheet fails here: use a token,
 * or add one to @hatoba/ui's tokens.css (or the app's own, for Hatoba's frame) when none fits.
 */

const SRC = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const UI_TOKENS = createRequire(import.meta.url).resolve("@hatoba/ui/tokens.css");
const UI_SRC = resolve(dirname(UI_TOKENS), "..");
const GUARDED = [SRC, UI_SRC];
const PROPS = ["font-size", "border-radius", "gap", "row-gap", "column-gap"];

// Stylesheets that draw something whose colors stay fixed whatever the theme, so they keep their
// own. Anything else that needs a new color gets a token.
const FIXED_COLORS: Record<string, string> = {
  "app/TrafficLights.module.css": "macOS's own window buttons",
  "features/settings/AppearancePane.module.css": "thumbnails of the light and dark windows",
  "features/terminal/Overlays.module.css": "dark panels over the terminal, which is dark in both themes",
  "features/onboarding/RecoveryCode.module.css": "the printed page",
};

// A mask reads only the alpha of its colors.
const MASKS = new Set(["mask-image", "-webkit-mask-image", "mask", "-webkit-mask"]);
// Every named color in CSS Color 4, so a stray `navy` or `tomato` fails as a hex code would.
const NAMED_COLORS = `
  aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood
  cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray
  darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen
  darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue
  firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew
  hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan
  lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray
  lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue
  mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred
  midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid
  palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple
  rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue
  slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white
  whitesmoke yellow yellowgreen
`
  .trim()
  .split(/\s+/);
const RAW_COLOR = new RegExp(
  String.raw`#[0-9a-f]{3,8}\b|(?<![\w-])(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(|(?<![\w-])(?:${NAMED_COLORS.join("|")})(?![\w-])`,
  "i",
);
// A file name or a string, such as url("teal.svg") or content: "Red", names no color.
const isRawColor = (value: string) => RAW_COLOR.test(value.replace(/url\([^)]*\)|"[^"]*"|'[^']*'/g, ""));

function cssFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = resolve(dir, entry.name);
    if (entry.isDirectory()) return cssFiles(path);
    return entry.name.endsWith(".css") ? [path] : [];
  });
}

type Declaration = { prop: string; value: string; line: number };

function declarations(css: string, props: string[] | null = PROPS): Declaration[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, " "));
  const found: Declaration[] = [];
  // Every declaration ends in ";" or "}", which tells it from a selector such as a:hover {.
  const name = props ? `(${props.join("|")})` : "([-\\w]+)";
  const pattern = new RegExp(`(?<![-\\w])${name}\\s*:\\s*([^;{}]*)(?=[;}])`, "g");
  for (const match of text.matchAll(pattern)) {
    found.push({
      prop: match[1],
      value: match[2].trim(),
      line: text.slice(0, match.index).split("\n").length,
    });
  }
  return found;
}

const TOKEN_FILES = [UI_TOKENS, resolve(SRC, "styles/tokens.css")];
const tokens = new Set(
  TOKEN_FILES.flatMap((file) => [...readFileSync(file, "utf8").matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1])),
);

describe("feature stylesheets", () => {
  const files = GUARDED.flatMap(cssFiles).filter((file) => !TOKEN_FILES.includes(file));
  const where = (file: string) =>
    file.startsWith(UI_SRC)
      ? `@hatoba/ui/${relative(UI_SRC, file).replace(/\\/g, "/")}`
      : relative(SRC, file).replace(/\\/g, "/");

  it("finds the stylesheets", () => {
    expect(files.length).toBeGreaterThan(20);
  });

  it("use tokens for text sizes, radii and gaps", () => {
    const raw = files.flatMap((file) =>
      declarations(readFileSync(file, "utf8"))
        .filter((d) => /(?<![\w.-])(?!0px)\d*\.?\d+px/.test(d.value))
        .map((d) => `${where(file)}:${d.line} ${d.prop}: ${d.value}`),
    );
    expect(raw).toEqual([]);
  });

  it("name tokens that exist", () => {
    const unknown = files.flatMap((file) =>
      declarations(readFileSync(file, "utf8")).flatMap((d) =>
        [...d.value.matchAll(/var\((--[\w-]+)/g)]
          .map((m) => m[1])
          .filter((name) => !tokens.has(name))
          .map((name) => `${where(file)}:${d.line} ${d.prop}: ${name}`),
      ),
    );
    expect(unknown).toEqual([]);
  });

  it("use tokens for colors", () => {
    const raw = files
      .filter((file) => !(where(file) in FIXED_COLORS))
      .flatMap((file) =>
        declarations(readFileSync(file, "utf8"), null)
          .filter((d) => !MASKS.has(d.prop) && isRawColor(d.value))
          .map((d) => `${where(file)}:${d.line} ${d.prop}: ${d.value.replace(/\s+/g, " ")}`),
      );
    expect(raw).toEqual([]);
  });

  it("keep fixed colors only where they are still needed", () => {
    const stale = Object.keys(FIXED_COLORS).filter((path) => {
      const file = files.find((f) => where(f) === path);
      return !file || !declarations(readFileSync(file, "utf8"), null).some((d) => isRawColor(d.value));
    });
    expect(stale).toEqual([]);
  });
});
