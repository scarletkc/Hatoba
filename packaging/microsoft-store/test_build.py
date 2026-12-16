"""Tests for build.py: python -m unittest discover -s packaging/microsoft-store"""
import contextlib
import csv
import io
import re
import shutil
import struct
import tempfile
import unittest
from pathlib import Path

import build

HERE = build.HERE
SOURCES = ("README.md", "en.md", "zh-CN.md", "zh-TW.md", "ja.md", "template.csv", "box-art.png", "poster-art.png")
SCREENSHOTS = ("ai-assistant.png", "ai-approval.png", "dashboard.png", "sync-deploy.png")
FOLDERS = {
    "en": "docs/media",
    "zh-CN": "apps/site/src/assets/screenshots/zh-CN",
    "zh-TW": "apps/site/src/assets/screenshots/zh-TW",
    "ja": "apps/site/src/assets/screenshots/ja",
}


def read_rows(path):
    with path.open(encoding="utf-8-sig", newline="") as file:
        return list(csv.reader(file))


def section(lang, name):
    """The non-blank lines of a section of a language file, read without build.py."""
    text = (HERE / f"{lang}.md").read_text(encoding="utf-8")
    body = re.search(rf"^## {re.escape(name)}\n(.*?)(?=^## |\Z)", text, re.S | re.M).group(1)
    return [line for line in body.splitlines() if line.strip()]


def fake_png(path, width, height):
    path.write_bytes(build.PNG_SIGNATURE + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", width, height) + b"\x08\x06\0\0\0")


class BuiltFolder(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.out = Path(cls.tmp.name) / "HatobaStore"
        cls.result = build.build()
        build.write(cls.result, cls.out)
        cls.rows = read_rows(cls.out / build.CSV_NAME)
        cls.header = cls.rows[0]
        cls.cells = {row[0]: dict(zip((build.COLUMNS[name] for name in cls.header[2:]), row[2:])) for row in cls.rows[1:]}

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_folder_holds_the_csv_and_18_images(self):
        expected = {build.CSV_NAME, "box-art.png", "poster-art.png"}
        expected |= {f"{lang}-{name}" for lang in build.LANGUAGES for name in SCREENSHOTS}
        self.assertEqual({entry.name for entry in self.out.iterdir()}, expected)
        self.assertEqual(len(expected), 19)

    def test_csv_keeps_the_template_format(self):
        data = (self.out / build.CSV_NAME).read_bytes()
        self.assertTrue(data.startswith(b"\xef\xbb\xbf"))
        self.assertNotIn(b"\r", data)
        self.assertFalse(data.endswith(b"\n"))
        template = read_rows(HERE / "template.csv")
        self.assertEqual(self.header, template[0])
        self.assertEqual([row[:2] for row in self.rows], [row[:2] for row in template])

    def test_csv_round_trips(self):
        buffer = io.StringIO()
        csv.writer(buffer, lineterminator="\n").writerows(self.rows)
        self.assertEqual(buffer.getvalue()[:-1].encode("utf-8-sig"), (self.out / build.CSV_NAME).read_bytes())

    def test_each_language_gets_its_own_text(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                cell = {field: values[lang] for field, values in self.cells.items()}
                self.assertEqual(cell["ProductName"], "Hatoba")
                self.assertEqual(cell["Copyright"], "Copyright © 2026 ScarletKc")
                self.assertEqual(cell["DevelopedBy"], "ScarletKc")
                self.assertEqual(cell["ShortDescription"], section(lang, "Short description")[0])
                self.assertEqual(cell["Description"], "\n\n".join(section(lang, "Description")))
                self.assertEqual(cell["Applicable license terms"], section(lang, "Applicable license terms")[0])
                features = [re.sub(r"^\d+\. ", "", line) for line in section(lang, "Product features")]
                keywords = [re.sub(r"^\d+\. ", "", line) for line in section(lang, "Keywords")]
                self.assertEqual(len(features), 19)
                self.assertEqual(len(keywords), 7)
                self.assertEqual([cell[f"ProductFeatures{n}"] for n in range(1, 20)], features)
                self.assertEqual(cell["ProductFeatures20"], "")
                self.assertEqual([cell[f"SearchTerms{n}"] for n in range(1, 8)], keywords)

    def test_description_keeps_paragraphs_and_punctuation(self):
        description = self.cells["Description"]
        self.assertEqual(description["en"].count("\n\n"), 3)
        self.assertIn("Hatoba keeps your servers, SSH keys, and terminal sessions", description["en"])
        self.assertIn("The assistant’s replies", description["en"])
        self.assertIn("Settings → About", description["en"])
        self.assertIn("“设置 → 关于”", description["zh-CN"])
        self.assertIn("「設定 → 關於」", description["zh-TW"])
        self.assertIn("「設定」→「情報」", description["ja"])
        self.assertNotIn("##", "".join(description.values()))

    def test_fields_without_a_source_stay_empty(self):
        filled = {"ProductName", "Description", "ShortDescription", "Applicable license terms", "Copyright", "DevelopedBy"}
        filled |= {f"ProductFeatures{n}" for n in range(1, 20)} | {f"SearchTerms{n}" for n in range(1, 8)}
        filled |= {"StoreLogos1", "StoreLogos2"} | {f"Screenshots{n}" for n in range(1, 5)}
        for field, values in self.cells.items():
            with self.subTest(field):
                if field in filled:
                    self.assertTrue(all(values.values()))
                else:
                    self.assertFalse(any(values.values()))

    def test_images_match_their_language(self):
        for lang in build.LANGUAGES:
            with self.subTest(lang):
                names = [self.cells[f"Screenshots{n}"][lang] for n in range(1, 5)]
                self.assertEqual(names, [f"{lang}-{name}" for name in SCREENSHOTS])
                for name, source in zip(names, SCREENSHOTS):
                    self.assertEqual((self.out / name).read_bytes(), (build.ROOT / FOLDERS[lang] / source).read_bytes())
                self.assertEqual(self.cells["StoreLogos1"][lang], "box-art.png")
                self.assertEqual(self.cells["StoreLogos2"][lang], "poster-art.png")
        self.assertEqual(build.png_size(self.out / "box-art.png"), (2160, 2160))
        self.assertEqual(build.png_size(self.out / "poster-art.png"), (1440, 2160))

    def test_a_new_build_replaces_an_earlier_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "HatobaStore"
            build.write(self.result, out)
            (out / "en-old-screenshot.png").write_bytes(b"")
            build.write(self.result, out)
            self.assertEqual(len(list(out.iterdir())), 19)
            self.assertFalse((out / "en-old-screenshot.png").exists())

    def test_refuses_a_folder_it_did_not_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "notes.txt").write_text("keep")
            (Path(tmp) / "photo.png").write_bytes(b"")
            with self.assertRaisesRegex(build.ListingError, "earlier build"):
                build.write(self.result, Path(tmp))
            self.assertTrue((Path(tmp) / "notes.txt").exists())
            self.assertTrue((Path(tmp) / "photo.png").exists())

    def test_refuses_a_folder_of_sources(self):
        for folder in (HERE, build.ROOT / FOLDERS["ja"]):
            with self.subTest(folder):
                with self.assertRaisesRegex(build.ListingError, "sources"):
                    build.write(self.result, folder)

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


class BrokenSources(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.here = Path(self.tmp.name)
        for name in SOURCES:
            shutil.copyfile(HERE / name, self.here / name)

    def tearDown(self):
        self.tmp.cleanup()

    def edit(self, name, old, new):
        path = self.here / name
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8", newline="\n")

    def assertFails(self, pattern):
        with self.assertRaisesRegex(build.ListingError, pattern):
            build.build(self.here)

    def test_reads_a_file_with_a_bom(self):
        path = self.here / "en.md"
        path.write_bytes(b"\xef\xbb\xbf" + path.read_bytes())
        result = build.build(self.here)
        self.assertNotIn("﻿", result.csv.decode("utf-8-sig"))

    def test_missing_section(self):
        text = (self.here / "ja.md").read_text(encoding="utf-8")
        start = text.index("## Keywords")
        self.edit("ja.md", text[start : text.index("## Applicable license terms")], "")
        self.assertFails("ja.md has no Keywords section")

    def test_section_no_field_takes(self):
        self.edit("en.md", "## Screenshots", "## What's new\n\nFaster sync.\n\n## Screenshots")
        self.assertFails("section that no field takes: What's new")

    def test_missing_language_file(self):
        (self.here / "zh-TW.md").unlink()
        self.assertFails("zh-TW.md is missing")

    def test_feature_numbering(self):
        self.edit("en.md", "3. A diff", "4. A diff")
        self.assertFails("numbers an item 4 where 3 belongs")

    def test_too_many_features(self):
        self.edit("en.md", "19. Mica and Snap Layouts on Windows 11", "19. Mica\n20. Snap Layouts\n21. Windows 11")
        self.assertFails("21 items, and the template has room for 20")

    def test_long_feature_is_not_cut(self):
        self.edit("zh-CN.md", "4. 为助手添加技能和 MCP 服务器", "4. " + "技" * 201)
        self.assertFails("201 characters, more than the 200")

    def test_too_many_keywords(self):
        self.edit("en.md", "7. server monitoring", "7. server monitoring\n8. ssh")
        self.assertFails("8 items, and the template has room for 7")

    def test_long_keyword(self):
        self.edit("en.md", "7. server monitoring", "7. " + "x" * 41)
        self.assertFails("41 characters, more than the 40")

    def test_too_many_keyword_words(self):
        self.edit("en.md", "7. server monitoring", "7. a b c d e f g h i j k l m")
        self.assertFails("22 words, more than the 21")

    def test_long_short_description(self):
        text = (self.here / "en.md").read_text(encoding="utf-8")
        old = text.split("## Short description\n\n")[1].split("\n")[0]
        self.edit("en.md", old, "x" * 271)
        self.assertFails("271 characters, more than the 270")

    def test_markdown_in_text(self):
        self.edit("en.md", "Hatoba keeps your servers", "**Hatoba** keeps your servers")
        self.assertFails("Markdown")

    def test_wrapped_paragraph(self):
        self.edit("en.md", "in one window. Connect", "in one window.\nConnect")
        self.assertFails("paragraph over 2 lines")

    def test_bullet_list_in_description(self):
        self.edit("ja.md", "Hatoba は、サーバー", "- Hatoba は、サーバー")
        self.assertFails("isn't a plain paragraph")

    def test_missing_screenshot(self):
        self.edit("zh-TW.md", "From `apps/site/src/assets/screenshots/zh-TW`.", "From `docs/nowhere`.")
        self.assertFails("docs/nowhere/ai-assistant.png is missing")

    def test_screenshot_folder_line(self):
        self.edit("en.md", "From `docs/media`.", "The screenshots in docs/media.")
        self.assertFails("must read From")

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


if __name__ == "__main__":
    unittest.main()
