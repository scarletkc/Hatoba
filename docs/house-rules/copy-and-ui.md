# Copy and UI

Rules for everything users see or read.

Two of them are stated in other docs, which win:

- UI is built from the shared components and design tokens in `packages/ui`, and copy goes in the
  locale files: [CONTRIBUTING.md](../../CONTRIBUTING.md#open-a-pull-request). Which component and
  token to use is in the [design language](../design.md).
- Check a changed page at the smallest window size with the AI panel open, in each language:
  [Run](../development.md#run).

The rest is stated only here.

## Judge like this

- **Do what comparable apps do, then decide yourself.** The apps are listed in
  [principle 5 of spec §3.2](../hatoba-spec.md#32-core-principles), which also limits the text
  shown up front. What modern apps ship beats older platform guidelines: buttons and menu items
  have no trailing "…" (#316) although the macOS and Windows guidelines ask for one. Only progress
  text and placeholders keep it. Conveniences survive the cuts: an MCP preset only fills in fields,
  but its "create token" link stays (#116).
- **Look up professional design systems too.** For a question of layout, emphasis or which component
  to use, read what current ones such as Fluent, Carbon and Primer say. Where modern apps clearly do
  otherwise, follow the apps.
- **Design for someone opening Hatoba for the first time.** Add no "moved here" hint, migration note
  or note for existing users.
- **Every sentence holds in every state, mode and platform.** *Counter-example: a Touch ID error told
  the user to use their master password, which is wrong for a vault unlocked with a PIN (#217).*
- **Leave out what users can't see.** Release notes and posts don't mention prompt rewrites or
  refactors.
- **Leave out a vendor's facts that go out of date**, such as the model IDs, prices or limits of a
  service. Point to the vendor's documentation instead. *Counter-example: an error named two Workers
  AI model IDs when Cloudflare already had four (#696).*

## UI copy

- English uses Title Case for buttons, menu items, tabs, section headers, setting labels that are
  noun phrases, and the titles of dialogs that do something. An icon button's tooltip is its name,
  so it is Title Case too. Sentence case is for switch labels, choices, the other tooltips, status
  lines, empty states and titles that are questions. The website uses sentence case for its buttons
  and links. No em dash, exclamation mark, "please" or "we".
- Labels say what happens, and don't read like their neighbors. "Auto-start" next to a Start button
  became "Start on connect" (#284), and "Leave Out of Dashboard" became "Don’t Read Usage" (#306).
- Hints show only when they apply, and never refer to something the reader hasn't seen (#234).
- Delete confirmations don't explain sync: "This can’t be undone." is enough.
- The UI implies nothing the user didn't do. The permission mode divider shows only when the mode
  changes, because on the first message it read like a switch nobody made (#160).

## Translations

- zh-TW is written for Taiwan, not converted: 「」 quotes and Taiwan terms (連線, 終端機, 連接埠轉送,
  工作階段). OpenCC gives a first draft at most (#329).
- Developer-facing errors stay in English, as other tools leave them: `AppError.detail` and
  messages from MCP servers. Translate a whole family of errors or none of it.
- Every language looks the same: the same sizes, weights and line heights, and no line break inside
  a CJK word.

## README, website and built-in skill

- The built-in `hatoba` skill names no outside tools, and no alternatives to what the app shows.
- The README's only media is the promo video. No screenshots, no translated README, no links to
  policy files.
- Positioning copy (the tagline, the README intro, the website's headings, the repository
  description) promises nothing about how the AI is provided: no "bring your own key", no "Hatoba
  runs no AI service".

## Look and behavior

- Nothing changes size when its state changes. A button doesn't carry status: progress goes in the
  status line (#284, #285, #305).
- Reuse a pattern the app already has before making a new one: the keys list works like the hosts
  list (#390), and key sequences are edited as chips like host tags (#234).
- AI surfaces follow Claude Code and Codex: the model picker on the right of the composer, the
  thinking level always shown, a context ring colored rather than labeled with a percentage.
- Follow the platform: no tray icon on macOS, menus that behave like native ones, and Ctrl with the
  mouse wheel changes the terminal's font size, not the window's.
