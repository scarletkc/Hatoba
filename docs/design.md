# Design language

What every screen in the desktop app is built from, so that a new screen looks like the ones beside it
whoever writes it. The components and tokens live in [`@hatoba/ui`](../packages/ui/README.md), and the
development build shows each of them in every state at `/?gallery`. How the UI should read and behave
is in [Copy and UI](house-rules/copy-and-ui.md).

## Tokens

Every color, text size, radius and gap comes from a token. `packages/ui/src/styles/tokens.css` holds
the shared ones and `apps/desktop/src/styles/tokens.css` the ones only Hatoba's frame needs, such as
the terminal, brand logos and charts. These two files are the only places that hold raw values.

- Pick the token for the role, not for the value it has today: `--fg2` for secondary text, `--line`
  for a hairline, `--fg-on-accent` for a label on an accent, red or green fill, even where another
  token happens to be the same color.
- When no token fits, add one to the right tokens file, with a comment saying where it's used, and
  give it a dark value when it needs one. Don't add a near copy of a step that exists: a 5 px gap
  becomes `--space-4` or `--space-6`.
- A color that has to stay the same in both themes, because it draws something outside the app's
  theme, is the only exception. Add the stylesheet and the reason to `FIXED_COLORS` in
  `apps/desktop/src/styles/styles.test.ts`.

`apps/desktop/src/styles/styles.test.ts` holds both packages' stylesheets to this in CI.

## Components

Build from `@hatoba/ui` before writing markup and CSS of your own. A screen that needs something it
lacks gets the component added to `@hatoba/ui` and to the gallery, so the next screen can reuse it.
Reach for a raw `<button>` or `<input>` only for a control whose look is the content itself, such as
a color swatch or a row of a list, and say so in the `eslint-disable-next-line` comment that ESLint
then asks for.

| Need | Use |
| --- | --- |
| A command | `Button`: `primary` for the one main action, `danger` for one that deletes |
| A command shown as an icon | `IconButton` |
| A quiet command inside text or a row | `LinkButton`; `plain` for text that also does something, such as a version that copies itself |
| A command in a popover, under what the popover shows | `PopoverItem` |
| The header of something it shows and hides | `DisclosureButton`; `DisclosureCaret` in a header of your own |
| One choice from a few, all visible | `Segmented` |
| One choice from a few that takes a line or two each, in a form | `Radio` |
| One choice from many | `PopupSelect`, or `PopupButton` with a menu of your own when it holds more than one plain list |
| A typed value with usual ones to pick from | `ComboField` |
| One choice from a few that each need a sentence, such as the first step of a setup | `OptionCards` of `OptionCard`s |
| On or off | `Switch` for a setting that applies at once, `Checkbox` for a choice a form submits |
| What a list above shows, such as only favorites | `FilterButton` |
| Actions on a row or a view | `Menu` and `useMenu`, or `ContextMenu` on right-click |
| A settings page | `PageHeader`, then `Section` and `Group` of `Row`s |
| A form field with its label and error | `FormRow` around `TextField` or `TextArea` |
| A list of things | `ListRow`, with `EmptyState` when there are none |
| The part of a row that opens it, beside the row's own buttons and switches | `RowButton` |
| A new name for something, typed in its own row | `NameField` |
| A task that needs a form | `FormSheet`, or `Sheet` with `SheetHeader` and `SheetActions` |
| A field or two that need no sheet, such as a new name or the master password | `FormDialog` |
| A question before a step that can't be undone | `confirm()` |
| A dialog with its own actions | `Dialog`, with a `DialogList` of the things it is about |
| Progress or the result of a step on the screen | `StatusLine` |
| A short hint, warning or error under a control | `HintText`, `WarningText`, `ErrorText` |
| A short note about an action that has no place on screen to show it, such as a failed copy | `toast()` |
| A note that stays on a step or in a dialog | `Callout` |
| A state or label on a row | `Chip` |
| A small label beside a name, such as Default | `Badge` |
| A host's or snippet's tag | `Tag` |
| Waiting | `Spinner`, or the `spin` prop on an icon that stands for the work, such as a refresh |
| An icon | `Icon`, with a Phosphor name |

`primary` marks the one thing a screen is for, such as confirming a dialog or adding the first item to
an empty list. Once a list has rows, they are what people came for, so the New or Add button above
them and the buttons on the rows are plain. In a question that starts on Cancel, so that Enter loses
nothing, Cancel is the `primary`.

The code font is for what people type or copy as it stands: commands, addresses, paths, IDs, key
types. Words, names, counts, sizes and the app's own shortcuts are in the UI font, and only a tooltip
puts its shortcut in a box.

The highlighted row of a menu, and of a list that completes what is typed, looks as in the system's own
menus: on macOS the accent color with everything on the row in white, on Windows and Linux the neutral
`--fill`. `Menu` does this itself. A completion list with rows of its own puts
`overlayStyles.completionActive` on the row, which also turns the text tokens white inside it, so take
the colors of what the row holds from `--fg`, `--fg2` and `--fg3`.

## Layout

Space things apart with `gap` and the `--space-*` steps, round corners with the `--radius-*` step for
their level, and animate with the `--motion-*` durations and `--ease-*` curves. The comments in
`packages/ui/src/styles/tokens.css` say which radius goes with which level, and which durations
reduced motion turns off.
