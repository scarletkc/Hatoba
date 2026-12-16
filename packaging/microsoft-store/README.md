# Microsoft Store listing

The text and images of Hatoba's Store listing in Partner Center, one listing per language. [Microsoft Store](../../docs/releasing.md#microsoft-store) covers the product, its package, and its updates.

## Text

Each language has its own file for the fields that are written in that language: [English](en.md), [Simplified Chinese](zh-CN.md), [Traditional Chinese](zh-TW.md), and [Japanese](ja.md). Copy the fields from the rendered page: each paragraph of a description as it is, and each item of a list into its own box.

These fields are the same in every language:

| Field | Value |
|---|---|
| Product name | Hatoba |
| What's new in this version | Empty, so that an update changes only the package URL |
| Additional system requirements | Empty |
| Copyright and trademark info | Copyright © 2026 ScarletKc |
| Developed by | ScarletKc |

Every description says that the assistant's replies come from generative AI and how to report one, as Store policy 11.16 asks.

## Images

| Field | File |
|---|---|
| 1:1 box art | [`box-art.png`](box-art.png), 2160×2160 |
| 2:3 poster art | [`poster-art.png`](poster-art.png), 1440×2160 |
| Screenshots | `ai-assistant.png`, `ai-approval.png`, `dashboard.png` and `sync-deploy.png`, in this order, from the folder below |

| Language | Screenshots |
|---|---|
| English | [`docs/media`](../../docs/media) |
| Simplified Chinese | [`apps/site/src/assets/screenshots/zh-CN`](../../apps/site/src/assets/screenshots/zh-CN) |
| Traditional Chinese | [`apps/site/src/assets/screenshots/zh-TW`](../../apps/site/src/assets/screenshots/zh-TW) |
| Japanese | [`apps/site/src/assets/screenshots/ja`](../../apps/site/src/assets/screenshots/ja) |

The box art and the poster art carry no text but the name, so every language uses the same two. They come from the app icon and [`poster.html`](poster.html):

```sh
python packaging/microsoft-store/render.py
```

It needs Playwright's Chromium and `pnpm install`, like the social preview in [`scripts/media`](../../scripts/media/README.md), which also makes the screenshots. Upload the images again in every listing after they change.
