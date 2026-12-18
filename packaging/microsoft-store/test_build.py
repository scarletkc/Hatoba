"""Tests for build.py: python -m unittest discover -s packaging/microsoft-store

Most tests read a small listing of their own, so that rewording the real one changes no test. One
class reads the real listing and checks only that it passes.
"""
import contextlib
import io
import struct
import tempfile
import unittest
import zlib
from pathlib import Path

import build

HERE = build.HERE
SCREENSHOTS = ("one.png", "two.png")
README = """\
# Listing

| Field | Value |
|---|---|
| Product name | Hatoba |
| What's new in this version | Empty, so that an update changes only the package URL |
| Additional system requirements | Empty |
| Copyright and trademark info | Copyright © 2026 ScarletKc |
| Developed by | ScarletKc |

| Field | File |
|---|---|
| 1:1 box art | [`box-art.png`](box-art.png), 2160×2160 |
| 2:3 poster art | [`poster-art.png`](poster-art.png), 1440×2160 |
| Screenshots | `one.png` and `two.png`, in this order |
"""


def listing(lang):
    return f"""\
# Store listing: {lang}

## Short description

Short description in {lang}.

## Description

The first paragraph in {lang}, with a comma and a "straight quote".

The second → with “curly quotes”, 「括弧」 and the 中文 of {lang}.

## Product features

1. First feature in {lang}
2. Second feature, with a comma
3. Third feature

## Keywords

1. ssh client
2. {lang}

## Applicable license terms

Hatoba is released under the MIT license. https://example.com/{lang}

## Screenshots

From `shots/{lang}`.
"""


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def fake_png(path, width, height, tag=b""):
    """A PNG whose chunks and CRCs are whole; `tag` makes its bytes differ from another's."""
    ihdr = chunk(b"IHDR", struct.pack(">II", width, height) + b"\x08\x06\0\0\0")
    path.write_bytes(build.PNG_SIGNATURE + ihdr + chunk(b"IDAT", zlib.compress(tag)) + chunk(b"IEND", b""))


class Sources(unittest.TestCase):
    """A listing in a temporary folder: `here` holds the text and the logos, `root` the screenshots."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.here = self.root / "store"
        self.here.mkdir()
        (self.here / "README.md").write_text(README, encoding="utf-8")
        fake_png(self.here / "box-art.png", 2160, 2160)
        fake_png(self.here / "poster-art.png", 1440, 2160)
        for lang in build.LANGUAGES:
            (self.here / f"{lang}.md").write_text(listing(lang), encoding="utf-8")
            (self.root / "shots" / lang).mkdir(parents=True)
            for name in SCREENSHOTS:
                fake_png(self.root / "shots" / lang / name, 2880, 1800, f"{lang}/{name}".encode())

    def tearDown(self):
        self.tmp.cleanup()

    def read(self):
        return build.read_listings(self.here, self.root)

    def edit(self, name, old, new):
        path = self.here / name
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8", newline="\n")

    def assertFails(self, pattern):
        with self.assertRaisesRegex(build.ListingError, pattern):
            self.read()


class Read(Sources):
    def setUp(self):
        super().setUp()
        self.listings = self.read()

    def test_each_language_gets_its_own_text(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                listing = self.listings.by_language[lang]
                self.assertEqual(listing.short_description, f"Short description in {lang}.")
                self.assertEqual(
                    listing.description,
                    [
                        f'The first paragraph in {lang}, with a comma and a "straight quote".',
                        f"The second → with “curly quotes”, 「括弧」 and the 中文 of {lang}.",
                    ],
                )
                self.assertEqual(listing.features, [f"First feature in {lang}", "Second feature, with a comma", "Third feature"])
                self.assertEqual(listing.keywords, ["ssh client", lang])
                self.assertEqual(listing.license_terms, f"Hatoba is released under the MIT license. https://example.com/{lang}")

    def test_every_language_gets_the_shared_fields(self):
        shared = self.listings.shared
        self.assertEqual((shared.product_name, shared.copyright, shared.developed_by), ("Hatoba", "Copyright © 2026 ScarletKc", "ScarletKc"))
        self.assertEqual((shared.box_art, shared.poster_art), (self.here / "box-art.png", self.here / "poster-art.png"))

    def test_each_language_gets_its_own_screenshots(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                self.assertEqual(self.listings.screenshots[lang], [self.root / "shots" / lang / name for name in SCREENSHOTS])


class BrokenSources(Sources):
    def test_reads_a_file_with_a_bom(self):
        path = self.here / "en.md"
        path.write_bytes(b"\xef\xbb\xbf" + path.read_bytes())
        self.assertEqual(self.read().by_language["en"].short_description, "Short description in en.")

    def test_missing_section(self):
        self.edit("ja.md", "## Keywords\n\n1. ssh client\n2. ja\n\n", "")
        self.assertFails("ja.md has no Keywords section")

    def test_section_no_field_takes(self):
        self.edit("en.md", "## Screenshots", "## What's new\n\nFaster sync.\n\n## Screenshots")
        self.assertFails("section that no field takes: What's new")

    def test_repeated_section(self):
        self.edit("en.md", "## Screenshots", "## Keywords\n\n1. ssh\n\n## Screenshots")
        self.assertFails("repeats the section Keywords")

    def test_missing_language_file(self):
        (self.here / "zh-TW.md").unlink()
        self.assertFails("zh-TW.md is missing")

    def test_feature_numbering(self):
        self.edit("en.md", "2. Second feature", "3. Second feature")
        self.assertFails("numbers an item 3 where 2 belongs")

    def test_too_many_features(self):
        features = "\n".join(f"{n}. Feature {n}" for n in range(1, 22))
        self.edit("en.md", "1. First feature in en\n2. Second feature, with a comma\n3. Third feature", features)
        self.assertFails("Product features has 21 items, more than the 20")

    def test_long_feature_is_not_cut(self):
        self.edit("zh-CN.md", "3. Third feature", "3. " + "技" * 201)
        self.assertFails("201 characters, more than the 200")

    def test_too_many_keywords(self):
        keywords = "\n".join(f"{n}. term{n}" for n in range(1, 9))
        self.edit("en.md", "1. ssh client\n2. en", keywords)
        self.assertFails("Keywords has 8 items, more than the 7")

    def test_long_keyword(self):
        self.edit("en.md", "2. en", "2. " + "x" * 31)
        self.assertFails("31 characters, more than the 30")

    def test_too_many_keyword_words(self):
        self.edit("en.md", "1. ssh client\n2. en", "1. " + " ".join("abcdefghijk") + "\n2. " + " ".join("lmnopqrstuv"))
        self.assertFails("22 words, more than the 21")

    def test_long_short_description(self):
        self.edit("en.md", "Short description in en.", "x" * 271)
        self.assertFails("271 characters, more than the 270")

    def test_long_description(self):
        self.edit("ja.md", "The first paragraph in ja", "x" * 10_001)
        self.assertFails(r"\d+ characters, more than the 10000")

    def test_markdown_in_text(self):
        self.edit("en.md", "The first paragraph", "**The** first paragraph")
        self.assertFails("Markdown")

    def test_emphasis_and_strikethrough_in_text(self):
        for marked in ("*first*", "_first_", "~~first~~"):
            with self.subTest(marked):
                self.edit("en.md", "The first paragraph", f"The {marked} paragraph")
                self.assertFails("Markdown")
                self.edit("en.md", f"The {marked} paragraph", "The first paragraph")

    def test_asterisks_and_underscores_that_are_not_markdown(self):
        self.edit("en.md", "with a comma and", "with 2 * 3 = 6, snake_case, ~/.ssh and")
        self.read()

    def test_link_in_text(self):
        self.edit("en.md", "https://example.com/en", "[the license](https://example.com/en)")
        self.assertFails("Markdown")

    def test_wrapped_paragraph(self):
        self.edit("en.md", "with a comma and", "with a comma\nand")
        self.assertFails("paragraph over 2 lines")

    def test_bullet_list_in_description(self):
        self.edit("ja.md", "The first paragraph", "- The first paragraph")
        self.assertFails("isn't a plain paragraph")

    def test_two_paragraphs_in_a_one_paragraph_field(self):
        self.edit("en.md", "Short description in en.", "Short description.\n\nAnother one.")
        self.assertFails("Short description has 2 paragraphs and takes one")

    def test_screenshot_named_without_backticks(self):
        self.edit("README.md", "`one.png` and `two.png`", "`one.png` and two.png")
        self.assertFails("must name every PNG in backticks")

    def test_screenshot_named_twice(self):
        self.edit("README.md", "`one.png` and `two.png`", "`one.png` and `one.png`")
        self.assertFails("names a PNG twice")

    def test_missing_screenshot(self):
        (self.root / "shots" / "zh-TW" / "two.png").unlink()
        self.assertFails("zh-TW/two.png is missing")

    def test_screenshot_folder_line(self):
        self.edit("en.md", "From `shots/en`.", "The screenshots in shots/en.")
        self.assertFails("must read From")

    def test_small_screenshot(self):
        fake_png(self.root / "shots" / "ja" / "one.png", 1280, 720)
        self.assertFails("is 1280×720, a size the Store doesn't take for a screenshot")

    def test_box_art_differs_from_readme(self):
        fake_png(self.here / "box-art.png", 1080, 1080)
        self.assertFails("is 1080×1080, and .*README.md says 2160×2160")

    def test_box_art_size_the_store_refuses(self):
        self.edit("README.md", "2160×2160", "1000×1000")
        fake_png(self.here / "box-art.png", 1000, 1000)
        self.assertFails("a size the Store doesn't take for box art")

    def test_not_a_png(self):
        (self.here / "poster-art.png").write_bytes(b"not an image")
        self.assertFails("is not a PNG")

    def test_cut_off_png(self):
        path = self.root / "shots" / "en" / "one.png"
        path.write_bytes(path.read_bytes()[:-20])
        self.assertFails("en/one.png is cut off")

    def test_damaged_png(self):
        path = self.root / "shots" / "en" / "two.png"
        data = bytearray(path.read_bytes())
        data[45] ^= 0xFF
        path.write_bytes(bytes(data))
        self.assertFails("en/two.png is damaged: its IDAT chunk fails its CRC")

    def test_whats_new_must_stay_empty(self):
        self.edit("README.md", "| What's new in this version | Empty,", "| What's new in this version | Faster sync,")
        self.assertFails("What's new in this version must start with Empty")

    def test_missing_shared_field(self):
        self.edit("README.md", "| Developed by | ScarletKc |\n", "")
        self.assertFails("no table row for Developed by")

    def test_too_many_screenshots(self):
        names = ", ".join(f"`shot{n}.png`" for n in range(1, 12))
        self.edit("README.md", "`one.png` and `two.png`, in this order", names)
        self.assertFails("Screenshots names 11 PNGs, more than the 10")

    def test_main_reports_an_error(self):
        (self.here / "ja.md").unlink()
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            self.assertEqual(build.main(self.here, self.root), 1)
        self.assertIn("error: store/ja.md is missing", stderr.getvalue().replace(self.root.resolve().as_posix() + "/", ""))


class RealListing(unittest.TestCase):
    """The listing in this folder passes the checks."""

    def test_passes_the_checks(self):
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            self.assertEqual(build.main(), 0)
        self.assertRegex(stdout.getvalue(), r"^Checked the text of 4 languages and \d+ images\n$")


if __name__ == "__main__":
    unittest.main()
