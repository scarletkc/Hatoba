# Microsoft Store listing

The text and images of Hatoba's Store listing in Partner Center, one listing per language. [Microsoft Store](../../docs/releasing.md#microsoft-store) covers the product, its package, and its updates.

## Text

Each language has its own file for the fields that are written in that language: [English](en.md), [Simplified Chinese](zh-CN.md), [Traditional Chinese](zh-TW.md), and [Japanese](ja.md). These files are where the listing is edited. Each field is a section, a description has one paragraph per line, and the features and keywords are numbered lists. No other Markdown goes in a field, since the Store would show it as it is.

These fields are the same in every language:

| Field | Value |
|---|---|
| Product name | Hatoba |
| What's new in this version | Empty, so that a release needs no text written for the Store |
| Additional system requirements | Empty |
| Copyright and trademark info | Copyright © 2026 ScarletKc |
| Developed by | ScarletKc |

Every description says that the assistant's replies come from generative AI and how to report one, as Store policy 11.16 asks.

## Images

| Field | File |
|---|---|
| 1:1 box art | [`box-art.png`](box-art.png), 2160×2160 |
| 2:3 poster art | [`poster-art.png`](poster-art.png), 1440×2160 |
| Screenshots | `ai-assistant.png`, `ai-approval.png`, `dashboard.png` and `sync-deploy.png`, in this order, from the folder that each language file names |

The box art and the poster art carry no text but the name, so every language uses the same two. They come from the app icon and [`poster.html`](poster.html):

```sh
python packaging/microsoft-store/render.py
```

It needs Playwright's Chromium and `pnpm install`, like the social preview in [`scripts/media`](../../scripts/media/README.md), which also makes the screenshots.

## Update the Store

Each stable release brings the Store's listing to these files, and so does a run of the Microsoft Store workflow by hand between releases: [Microsoft Store](../../docs/releasing.md#microsoft-store) describes both. [`submit.py`](submit.py) does it through the Store's submission API: it compares the draft submission with the text and images here, writes what differs, and submits the draft. Its tests run with those of `build.py`, below.

## Import into Partner Center

A submission made by hand, as the first one is, imports the listings from a folder that `build.py` builds. It needs only Python 3:

```sh
python packaging/microsoft-store/build.py
```

It writes `out/HatobaStore` next to itself, which Git ignores:

```text
HatobaStore/
├── Hatoba.csv            every field of the four listings
├── box-art.png
├── poster-art.png
├── en-ai-assistant.png   and the other three screenshots, in the order above
├── zh-CN-ai-assistant.png
├── zh-TW-ai-assistant.png
└── ja-ai-assistant.png
```

It writes nothing when a field is missing, holds other Markdown, is longer than the Store takes, or has more items than the listing has fields for, or when an image is missing, damaged, or a size the Store doesn't take. It replaces the folder only once the new one is complete, and only when the folder holds nothing but an earlier build: a `Hatoba.csv` and the images it names. `--check` checks without writing, and `python -m unittest discover -s packaging/microsoft-store` runs its tests, as CI does.

In Partner Center, open the Store listing page of Hatoba's submission, choose **Import listing**, and upload the `HatobaStore` folder. Check each language's listing before you submit.

`Hatoba.csv` follows [`template.csv`](template.csv), an empty listing exported with **Export listing**, field for field. Partner Center names its language columns in the language of its own interface, Chinese here, and `build.py` knows only those names: to import from another interface language, export a new template and add its column names to `COLUMNS`.
