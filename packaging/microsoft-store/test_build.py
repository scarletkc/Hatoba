"""Tests for build.py: python -m unittest discover -s packaging/microsoft-store

Most tests build a small listing of their own, so that rewording the real one changes no test. One
class builds the real listing and checks only that it builds and that the folder agrees with it.
"""
import contextlib
import csv
import io
import re
import shutil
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


def read_rows(path):
    with path.open(encoding="utf-8-sig", newline="") as file:
        return list(csv.reader(file))


class Sources(unittest.TestCase):
    """A listing in a temporary folder: `here` holds the text and the logos, `root` the screenshots."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.here = self.root / "store"
        self.here.mkdir()
        shutil.copyfile(HERE / "template.csv", self.here / "template.csv")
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

    def build(self):
        return build.build(self.here, self.root)

    def edit(self, name, old, new):
        path = self.here / name
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8", newline="\n")

    def assertFails(self, pattern):
        with self.assertRaisesRegex(build.ListingError, pattern):
            self.build()


class Folder(Sources):
    def setUp(self):
        super().setUp()
        self.result = self.build()
        self.out = self.root / "out" / "HatobaStore"
        build.write(self.result, self.out)
        self.rows = read_rows(self.out / build.CSV_NAME)
        langs = [build.COLUMNS[name] for name in self.rows[0][2:]]
        self.cells = {row[0]: dict(zip(langs, row[2:])) for row in self.rows[1:]}

    def test_folder_holds_the_csv_and_the_images(self):
        expected = {build.CSV_NAME, "box-art.png", "poster-art.png"}
        expected |= {f"{lang}-{name}" for lang in build.LANGUAGES for name in SCREENSHOTS}
        self.assertEqual({entry.name for entry in self.out.iterdir()}, expected)

    def test_csv_keeps_the_template_format(self):
        data = (self.out / build.CSV_NAME).read_bytes()
        self.assertTrue(data.startswith(b"\xef\xbb\xbf"))
        self.assertNotIn(b"\r", data)
        self.assertFalse(data.endswith(b"\n"))
        template = read_rows(HERE / "template.csv")
        self.assertEqual(self.rows[0], template[0])
        self.assertEqual([row[:2] for row in self.rows], [row[:2] for row in template])

    def test_encode_writes_the_template_byte_for_byte(self):
        template = HERE / "template.csv"
        self.assertEqual(build.encode(read_rows(template)), template.read_bytes())

    def test_each_language_gets_its_own_text(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                cell = {field: values[lang] for field, values in self.cells.items()}
                self.assertEqual(cell["ProductName"], "Hatoba")
                self.assertEqual(cell["Copyright"], "Copyright © 2026 ScarletKc")
                self.assertEqual(cell["DevelopedBy"], "ScarletKc")
                self.assertEqual(cell["ShortDescription"], f"Short description in {lang}.")
                self.assertEqual(
                    cell["Description"],
                    f'The first paragraph in {lang}, with a comma and a "straight quote".\n\n'
                    f"The second → with “curly quotes”, 「括弧」 and the 中文 of {lang}.",
                )
                features = [cell[f"ProductFeatures{n}"] for n in range(1, 4)]
                self.assertEqual(features, [f"First feature in {lang}", "Second feature, with a comma", "Third feature"])
                self.assertEqual([cell["SearchTerms1"], cell["SearchTerms2"]], ["ssh client", lang])
                self.assertEqual(cell["Applicable license terms"], f"Hatoba is released under the MIT license. https://example.com/{lang}")

    def test_quotes_commas_and_line_breaks_are_quoted(self):
        text = (self.out / build.CSV_NAME).read_text(encoding="utf-8-sig")
        self.assertIn('"The first paragraph in en, with a comma and a ""straight quote"".\n\nThe second', text)
        self.assertIn('"Second feature, with a comma"', text)

    def test_fields_without_a_source_stay_empty(self):
        filled = {"ProductName", "Description", "ShortDescription", "Applicable license terms", "Copyright", "DevelopedBy"}
        filled |= {"ProductFeatures1", "ProductFeatures2", "ProductFeatures3", "SearchTerms1", "SearchTerms2"}
        filled |= {"StoreLogos1", "StoreLogos2", "Screenshots1", "Screenshots2"}
        for field, values in self.cells.items():
            with self.subTest(field):
                if field in filled:
                    self.assertTrue(all(values.values()))
                else:
                    self.assertFalse(any(values.values()))

    def test_images_match_their_language(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                names = [self.cells["Screenshots1"][lang], self.cells["Screenshots2"][lang]]
                self.assertEqual(names, [f"{lang}-one.png", f"{lang}-two.png"])
                for name, source in zip(names, SCREENSHOTS):
                    self.assertEqual((self.out / name).read_bytes(), (self.root / "shots" / lang / source).read_bytes())
                self.assertEqual(self.cells["StoreLogos1"][lang], "box-art.png")
                self.assertEqual(self.cells["StoreLogos2"][lang], "poster-art.png")

    def test_a_new_build_replaces_an_earlier_one(self):
        # An earlier build whose CSV named a third English screenshot.
        rows = read_rows(self.out / build.CSV_NAME)
        rows[[row[0] for row in rows].index("Screenshots3")][self.rows[0].index("英语")] = "en-old-screenshot.png"
        (self.out / build.CSV_NAME).write_bytes(build.encode(rows))
        (self.out / "en-old-screenshot.png").write_bytes(b"")
        build.write(self.result, self.out)
        self.assertEqual(len(list(self.out.iterdir())), 3 + 2 * len(build.LANGUAGES))
        self.assertFalse((self.out / "en-old-screenshot.png").exists())

    def test_keeps_a_file_an_earlier_build_did_not_write(self):
        (self.out / "en-backup.png").write_bytes(b"keep")
        with self.assertRaisesRegex(build.ListingError, "holds en-backup.png, which no earlier build wrote"):
            build.write(self.result, self.out)
        self.assertEqual((self.out / "en-backup.png").read_bytes(), b"keep")
        self.assertTrue((self.out / build.CSV_NAME).exists())

    def test_a_failed_build_leaves_the_earlier_one(self):
        before = {entry.name: entry.read_bytes() for entry in self.out.iterdir()}
        (self.root / "shots" / "ja" / "two.png").unlink()
        broken = build.Build(csv=self.result.csv, images=self.result.images)
        with self.assertRaises(OSError):
            build.write(broken, self.out)
        self.assertEqual({entry.name: entry.read_bytes() for entry in self.out.iterdir()}, before)
        self.assertEqual([entry.name for entry in self.out.parent.iterdir()], ["HatobaStore"])

    def test_refuses_a_folder_it_did_not_write(self):
        other = self.root / "other"
        other.mkdir()
        (other / "photo.png").write_bytes(b"")
        with self.assertRaisesRegex(build.ListingError, "which no earlier build wrote"):
            build.write(self.result, other)
        other = self.root / "other2"
        other.mkdir()
        (other / "notes.txt").write_text("keep")
        (other / "photo.png").write_bytes(b"")
        with self.assertRaisesRegex(build.ListingError, "which no earlier build wrote"):
            build.write(self.result, other)
        self.assertEqual({entry.name for entry in other.iterdir()}, {"notes.txt", "photo.png"})

    def test_refuses_a_folder_of_sources(self):
        for folder in (self.here, self.root / "shots" / "ja"):
            with self.subTest(folder):
                with self.assertRaisesRegex(build.ListingError, "sources"):
                    build.write(self.result, folder, self.here)


class BrokenSources(Sources):
    def test_reads_a_file_with_a_bom(self):
        path = self.here / "en.md"
        path.write_bytes(b"\xef\xbb\xbf" + path.read_bytes())
        self.assertNotIn("﻿", self.build().csv.decode("utf-8-sig"))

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
        self.assertFails("21 items, and the template has room for 20")

    def test_long_feature_is_not_cut(self):
        self.edit("zh-CN.md", "3. Third feature", "3. " + "技" * 201)
        self.assertFails("201 characters, more than the 200")

    def test_too_many_keywords(self):
        keywords = "\n".join(f"{n}. term{n}" for n in range(1, 9))
        self.edit("en.md", "1. ssh client\n2. en", keywords)
        self.assertFails("8 items, and the template has room for 7")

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
        self.build()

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

    def test_filled_template(self):
        self.edit("template.csv", "ProductName,Text,,,,", "ProductName,Text,Hatoba,,,")
        self.assertFails("empty export")

    def test_template_in_another_interface_language(self):
        self.edit("template.csv", "英语", "English")
        self.assertFails("language column this script doesn't know: English")


class RealListing(unittest.TestCase):
    """The listing in this folder builds, and its folder agrees with it."""

    def test_builds_and_names_only_images_it_holds(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "HatobaStore"
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(build.main(["--out", str(out)]), 0)
            rows = read_rows(out / build.CSV_NAME)
            images = {cell for row in rows[1:] if re.fullmatch(r"StoreLogos\d+|Screenshots\d+", row[0]) for cell in row[2:] if cell}
            self.assertEqual(images | {build.CSV_NAME}, {entry.name for entry in out.iterdir()})
            for lang, column in zip((build.COLUMNS[name] for name in rows[0][2:]), range(2, len(rows[0]))):
                with self.subTest(lang):
                    text = (HERE / f"{lang}.md").read_text(encoding="utf-8")
                    for field, section in (("ProductFeatures", "Product features"), ("SearchTerms", "Keywords")):
                        body = text.split(f"## {section}\n", 1)[1].split("\n## ", 1)[0]
                        items = re.findall(r"^\d+\. ", body, re.M)
                        filled = [row for row in rows if re.fullmatch(rf"{field}\d+", row[0]) and row[column]]
                        self.assertEqual(len(filled), len(items))

    def test_check_writes_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "HatobaStore"
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(build.main(["--check", "--out", str(out)]), 0)
            self.assertFalse(out.exists())

    def test_main_reports_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "file"
            out.write_text("")
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                self.assertEqual(build.main(["--out", str(out)]), 1)
            self.assertIn("is not a folder", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
