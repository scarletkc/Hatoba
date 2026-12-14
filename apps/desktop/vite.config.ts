import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath, URL } from "node:url";

const host = process.env.TAURI_DEV_HOST;

/** Keeps only woff2 (and local()) entries in a `@font-face` `src` list when a woff2 entry is present. */
export function keepWoff2Sources(src: string): string {
  const entries: string[] = [];
  let start = 0;
  let depth = 0;
  let quote = "";
  for (let i = 0; i < src.length; i++) {
    const ch = src[i];
    if (quote) {
      if (ch === "\\" && i + 1 < src.length) i++;
      else if (ch === quote) quote = "";
    } else if (ch === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      i = end === -1 ? src.length : end + 1;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "(") {
      depth++;
    } else if (ch === ")" && depth > 0) {
      depth--;
    } else if (ch === "," && depth === 0) {
      entries.push(src.slice(start, i).trim());
      start = i + 1;
    }
  }
  entries.push(src.slice(start).trim());

  const isWoff2 = (entry: string) =>
    /format\(\s*["']?woff2["']?\s*\)/i.test(entry) ||
    /url\(\s*["']?[^)"']*\.woff2(?:[?#][^)"']*)?["']?\s*\)/i.test(entry);
  if (!entries.some(isWoff2)) return src;
  return entries.filter((entry) => isWoff2(entry) || /^local\(/i.test(entry)).join(", ");
}

/** The website's demo (`--mode demo`, src/ipc/mock/visitor.ts) stays out of search results, which show the site. */
const demoNoindex: Plugin = {
  name: "hatoba-demo-noindex",
  apply: (_, env) => env.mode === "demo",
  transformIndexHtml: () => [{ tag: "meta", attrs: { name: "robots", content: "noindex" }, injectTo: "head" }],
};

// https://v2.tauri.app/start/frontend/vite/
export default defineConfig({
  plugins: [react(), demoNoindex],
  css: {
    postcss: {
      plugins: [
        {
          // @phosphor-icons/web lists woff, ttf and svg fallbacks alongside woff2; every supported
          // WebView and browser uses woff2, so keeping only woff2 leaves the unused formats out of
          // the bundle.
          postcssPlugin: "hatoba-woff2-only-fonts",
          AtRule: {
            "font-face"(rule) {
              rule.walkDecls(/^src$/i, (decl) => {
                decl.value = keepWoff2Sources(decl.value);
              });
            },
          },
        },
      ],
    },
  },
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "es2022",
    minify: process.env.TAURI_ENV_DEBUG ? false : "esbuild",
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
  test: {
    environment: "jsdom",
    coverage: {
      provider: "v8",
      reporter: ["text", "lcov", "json-summary"],
      include: ["src/**/*.{ts,tsx}"],
      exclude: ["src/ipc/bindings.ts", "**/*.test.{ts,tsx}", "**/*.d.ts"],
    },
  },
});
