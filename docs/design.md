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

`styles.test.ts` fails CI on a raw color, a raw px text size, radius or gap, or a token name that
doesn't exist, in the app's stylesheets and in `@hatoba/ui`'s.

## Components

Build from `@hatoba/ui` before writing markup and CSS of your own. A screen that needs something it
lacks gets the component added to `@hatoba/ui` and to the gallery, so the next screen can reuse it.
Reach for a raw `<button>` or `<input>` only for a control whose look is the content itself, such as
a color swatch or a row of a list.

| Need | Use |
| --- | --- |
| A command | `Button`: `primary` for the one main action, `danger` for one that deletes |
| A command shown as an icon | `IconButton`, whose `label` is its tooltip |
| A quiet command inside text or a row | `LinkButton` |
| One choice from a few, all visible | `Segmented` |
| One choice from many | `PopupSelect` |
| On or off | `Switch` for a setting that applies at once, `Checkbox` for a choice a form submits |
| Actions on a row or a view | `Menu` and `useMenu`, or `ContextMenu` on right-click |
| A settings page | `PageHeader`, then `Section` and `Group` of `Row`s |
| A form field with its label and error | `FormRow` around `TextField` or `TextArea` |
| A list of things | `ListRow`, with `EmptyState` when there are none |
| A task that needs a form | `FormSheet`, or `Sheet` with `SheetHeader` and `SheetActions` |
| A question before a step that can't be undone | `confirm()` |
| A dialog with its own actions | `Dialog` |
| Progress or the result of a step on the screen | `StatusLine` |
| A short hint, warning or error under a control | `HintText`, `WarningText`, `ErrorText` |
| A short note about an action that has no place on screen to show it, such as a failed copy | `toast()` |
| A note that stays on a step or in a dialog | `Callout` |
| A state or label on a row | `Chip` |
| A small label beside a name, such as Default | `Badge` |
| A host's or snippet's tag | `Tag` |
| Waiting | `Spinner` |
| An icon | `Icon`, with a Phosphor name |

## Layout

- Space things apart with `gap` and the `--space-*` steps, and size rows with `--row`, which follows
  the list density setting.
- Round a corner with the radius for its level: `--radius-mark` for marks, `--radius-xs` for parts
  inside a control, `--radius-sm` for controls, `--radius-md` for popovers and menus, `--radius-lg`
  for groups and cards, `--radius-xl` for windows and dialogs.
- Take motion from the `--motion-*` durations and `--ease-*` curves. A fade of color or opacity takes
  `--motion-hover`, `--motion-fade` or, for a whole page, `--motion-page`, which stay with reduced
  motion. A move or resize takes `--motion-fast`, `--motion-base` or `--motion-slow`, which reduced
  motion sets to zero.
