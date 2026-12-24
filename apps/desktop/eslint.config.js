import { defineConfig } from "eslint/config";
import { baseConfig } from "../../eslint.base.mjs";

const SHARED_LAYERS = [
  "src/session/**/*.{ts,tsx}",
  "src/lib/**/*.{ts,tsx}",
  "src/ipc/**/*.{ts,tsx}",
  "src/i18n/**/*.{ts,tsx}",
  "src/app/store.ts",
];
const TESTS = "src/**/*.test.{ts,tsx}";

const NO_FEATURE_IMPORT = {
  selector: "ImportExpression[source.value=/^(@\\/|(\\.\\.\\/)+)features(\\/|$)/]",
  message: "Shared layers never import a feature (#346).",
};

// Each message names the shared code to use. SHARED_CODE lists the files that hold it.
const SHARED_CODE = ["src/i18n/index.ts", "src/lib/clipboard.ts", "src/lib/external.ts", "src/lib/native.ts"];
const REUSE = [
  {
    selector: "JSXOpeningElement[name.name=/^(button|input|select|textarea|dialog)$/]",
    message: "Use the control from @hatoba/ui, or add the one it lacks there (docs/design.md).",
  },
  {
    selector: "MemberExpression[object.name='controlStyles'][property.name!='reveal']",
    message: "Use the control from @hatoba/ui instead of its styles.",
  },
  {
    // A template that looks up one class, as in s[`dot_${state}`], is fine.
    selector: ["", "ConditionalExpression > "]
      .map((branch) => `JSXAttribute[name.name='className'] > JSXExpressionContainer > ${branch}TemplateLiteral`)
      .join(", "),
    message: "Join class names with cx() from @/lib/cx.",
  },
  {
    selector: ":matches(ImportExpression, ImportDeclaration)[source.value='@tauri-apps/plugin-dialog']",
    message: "Use pickOpenPath(), pickOpenPaths() or pickSavePath() from @/lib/native.",
  },
  {
    selector: "CallExpression[callee.property.name='createElement'][arguments.0.value='input']",
    message: "Use pickPageFiles() from @/lib/native.",
  },
  {
    selector:
      ":matches(:matches(ImportExpression, ImportDeclaration)[source.value='@tauri-apps/plugin-opener'], CallExpression[callee.object.name='window'][callee.property.name='open'])",
    message: "Use openExternal() from @/lib/external.",
  },
  {
    selector:
      ":matches(:matches(ImportExpression, ImportDeclaration)[source.value='@tauri-apps/plugin-clipboard-manager'], MemberExpression[object.name='navigator'][property.name='clipboard'])",
    message: "Use readClipboard() or writeClipboard() from @/lib/clipboard.",
  },
  {
    selector: "NewExpression[callee.object.name='Intl'][callee.property.name='Collator']",
    message: "Use nameCollator() from @/i18n.",
  },
];

export default defineConfig(
  ...baseConfig(import.meta.dirname, {
    ignores: ["dist", "e2e", "src-tauri", "src/ipc/bindings.ts"],
    rules: {
      // The app matches terminal escape sequences and control characters on purpose.
      "no-control-regex": "off",
      // These React Compiler rules report patterns the app uses on purpose: Date.now() during
      // render and module variables that remember UI state across mounts.
      "react-hooks/purity": "off",
      "react-hooks/globals": "off",
    },
  }),
  {
    // The raw controls from before this rule are counted in eslint-suppressions.json.
    files: ["src/**/*.{ts,tsx}"],
    ignores: [TESTS],
    rules: { "no-restricted-syntax": ["error", ...REUSE] },
  },
  {
    // Shared layers never import a feature (#346); visitorStart.ts drives the AI panel UI in --mode demo.
    files: SHARED_LAYERS,
    ignores: ["src/ipc/mock/visitorStart.ts"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          patterns: [
            {
              regex: "^(?:@/|(?:\\.\\./)+)features(?:/|$)",
              message: "Shared layers never import a feature (#346).",
            },
          ],
        },
      ],
      "no-restricted-syntax": ["error", NO_FEATURE_IMPORT, ...REUSE],
    },
  },
  {
    files: [...SHARED_CODE, "src/{session,lib,ipc,i18n}/**/*.test.{ts,tsx}"],
    rules: { "no-restricted-syntax": ["error", NO_FEATURE_IMPORT] },
  },
);
