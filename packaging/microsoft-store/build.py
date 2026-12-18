"""Build the folder that Partner Center imports Hatoba's Store listing from.

usage: python packaging/microsoft-store/build.py [--out DIR] [--check]

Takes the text from en.md, zh-CN.md, zh-TW.md, ja.md and README.md, the images that README.md and
each language's Screenshots section name, and the layout of template.csv, an empty listing that
Partner Center exported. Writes Hatoba.csv and the images it names to DIR, by default
out/HatobaStore next to this script. --check reads and checks everything without writing.
"""
import argparse
import csv
import io
import re
import shutil
import struct
import sys
import tempfile
import zlib
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CSV_NAME = "Hatoba.csv"

# Partner Center names the language columns in the language of its own interface: these are the
# headings of template.csv, which came from the Chinese one.
COLUMNS = {"中文(繁体)": "zh-TW", "中文(简体)": "zh-CN", "日语": "ja", "英语": "en"}
LANGUAGES = ("en", "zh-CN", "zh-TW", "ja")

# Limits of an EXE app's listing, from Partner Center's form and Microsoft's "Add and edit Store
# listing info" and "Screenshots and images" pages. How many features, search terms and
# screenshots fit comes from the numbered fields of template.csv.
MAX_DESCRIPTION = 10_000
# Partner Center takes 1,000 characters, but some of its views show only the first 270.
MAX_SHORT_DESCRIPTION = 270
MAX_FEATURE = 200
MAX_LICENSE_TERMS = 10_000
# Ten fewer than Partner Center's form takes: the submission API, which submit.py sends them to,
# refuses a longer one.
MAX_SEARCH_TERM = 30
MAX_SEARCH_TERM_WORDS = 21
MAX_IMAGE_BYTES = 50_000_000
BOX_ART_SIZES = {(1080, 1080), (2160, 2160)}
POSTER_ART_SIZES = {(720, 1080), (1440, 2160)}
SCREENSHOT_MIN = (1366, 768)
SCREENSHOT_MAX = (3840, 2160)

SECTIONS = ("Short description", "Description", "Product features", "Keywords", "Applicable license terms", "Screenshots")
# Text the Store would show as it is: Markdown emphasis, strikethrough, code, links and HTML. An
# asterisk or underscore counts where it can open emphasis, at the start of a word before a non-space.
INLINE_MARKDOWN = re.compile(r"`|\*\*|__|~~|\]\(|<[A-Za-z/!]|(?<![\w*])\*(?=\S)|(?<!\w)_(?=[^\s_])")
BLOCK_MARKDOWN = re.compile(r"^(#|>|[-*+] |\d+[.)] |\|)")
IMAGE_FIELD = re.compile(r"StoreLogos\d+|Screenshots\d+")
LIST_ITEM = re.compile(r"^(\d+)\. (\S.*)$")
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


class ListingError(Exception):
    """A problem in the listing's sources. Nothing is written while one exists."""


@dataclass
class Listing:
    short_description: str
    description: list[str]
    features: list[str]
    keywords: list[str]
    license_terms: str
    screenshots: Path


@dataclass
class Shared:
    product_name: str
    copyright: str
    developed_by: str
    box_art: Path
    poster_art: Path
    screenshots: list[str]


def rel(path):
    path = Path(path).resolve()
    try:
        return path.relative_to(ROOT).as_posix()
    except ValueError:
        return path.as_posix()


def plain(text, where):
    match = INLINE_MARKDOWN.search(text)
    if match:
        raise ListingError(f"{where} has Markdown ({match.group()!r}), which the Store would show as it is: {text}")
    return text


def blocks(lines):
    """Splits a section's lines into the groups that blank lines separate."""
    groups, current = [], []
    for line in lines:
        if line.strip():
            current.append(line)
        elif current:
            groups.append(current)
            current = []
    if current:
        groups.append(current)
    return groups


def paragraphs(lines, where):
    result = []
    for group in blocks(lines):
        if len(group) > 1:
            raise ListingError(f"{where} has a paragraph over {len(group)} lines: write each paragraph on one line")
        line = group[0]
        if line != line.strip() or BLOCK_MARKDOWN.match(line):
            raise ListingError(f"{where} has a line that isn't a plain paragraph: {line}")
        result.append(plain(line, where))
    if not result:
        raise ListingError(f"{where} is empty")
    return result


def one_paragraph(lines, where):
    found = paragraphs(lines, where)
    if len(found) != 1:
        raise ListingError(f"{where} has {len(found)} paragraphs and takes one")
    return found[0]


def numbered_list(lines, where):
    groups = blocks(lines)
    if len(groups) != 1:
        raise ListingError(f"{where} must be one numbered list with no blank lines in it")
    items = []
    for line in groups[0]:
        match = LIST_ITEM.match(line)
        if not match or line != line.rstrip():
            raise ListingError(f"{where} has a line that isn't a numbered list item: {line}")
        number, text = int(match.group(1)), match.group(2)
        if number != len(items) + 1:
            raise ListingError(f"{where} numbers an item {number} where {len(items) + 1} belongs: {line}")
        items.append(plain(text, where))
    return items


def sections(path):
    """Reads a Markdown file of a title and `## ` sections, each a list of its lines."""
    if not path.is_file():
        raise ListingError(f"{rel(path)} is missing")
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    found, current = {}, None
    for number, line in enumerate(lines, 1):
        if line.startswith("## "):
            current = line[3:].strip()
            if current in found:
                raise ListingError(f"{rel(path)}:{number} repeats the section {current}")
            found[current] = []
        elif current is not None:
            found[current].append(line)
        elif line.strip() and not line.startswith("# "):
            raise ListingError(f"{rel(path)}:{number} has text before the first section: {line}")
    return found


def read_listing(path, root=ROOT):
    found = sections(path)
    unknown = [name for name in found if name not in SECTIONS]
    if unknown:
        raise ListingError(f"{rel(path)} has a section that no field takes: {unknown[0]}")
    missing = [name for name in SECTIONS if name not in found]
    if missing:
        raise ListingError(f"{rel(path)} has no {missing[0]} section")

    def where(name):
        return f"{rel(path)}, {name}"

    folder = one_paragraph([line.replace("`", "") for line in found["Screenshots"]], where("Screenshots"))
    match = re.fullmatch(r"From ([^ ]+)\.", folder)
    if not match:
        raise ListingError(f"{where('Screenshots')} must read From `<folder>`.: {folder}")
    listing = Listing(
        short_description=one_paragraph(found["Short description"], where("Short description")),
        description=paragraphs(found["Description"], where("Description")),
        features=numbered_list(found["Product features"], where("Product features")),
        keywords=numbered_list(found["Keywords"], where("Keywords")),
        license_terms=one_paragraph(found["Applicable license terms"], where("Applicable license terms")),
        screenshots=root / match.group(1),
    )
    check_limits(listing, where)
    return listing


def check_limits(listing, where):
    def at_most(text, limit, name):
        if len(text) > limit:
            raise ListingError(f"{where(name)} has {len(text)} characters, more than the {limit} the Store takes: {text}")

    at_most(listing.short_description, MAX_SHORT_DESCRIPTION, "Short description")
    at_most("\n\n".join(listing.description), MAX_DESCRIPTION, "Description")
    at_most(listing.license_terms, MAX_LICENSE_TERMS, "Applicable license terms")
    for feature in listing.features:
        at_most(feature, MAX_FEATURE, "Product features")
    for keyword in listing.keywords:
        at_most(keyword, MAX_SEARCH_TERM, "Keywords")
    words = sum(len(keyword.split()) for keyword in listing.keywords)
    if words > MAX_SEARCH_TERM_WORDS:
        raise ListingError(f"{where('Keywords')} has {words} words, more than the {MAX_SEARCH_TERM_WORDS} the Store takes")


def table_rows(path):
    """Reads every row of every Markdown table in a file, keyed by its first cell, headers left out."""
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    rows = {}
    for index, line in enumerate(lines):
        if not line.startswith("|") or re.fullmatch(r"\|[\s:|-]+\|", line):
            continue
        if index + 1 < len(lines) and re.fullmatch(r"\|[\s:|-]+\|", lines[index + 1]):
            continue
        cells = [cell.strip() for cell in line.strip("|").split("|")]
        if cells[0] in rows:
            raise ListingError(f"{rel(path)}:{index + 1} repeats the row {cells[0]}")
        rows[cells[0]] = cells[1] if len(cells) > 1 else ""
    return rows


def read_shared(path):
    if not path.is_file():
        raise ListingError(f"{rel(path)} is missing")
    rows = table_rows(path)

    def cell(name):
        if name not in rows:
            raise ListingError(f"{rel(path)} has no table row for {name}")
        return rows[name]

    def text(name):
        value = plain(cell(name), f"{rel(path)}, {name}")
        if not value:
            raise ListingError(f"{rel(path)}, {name} is empty")
        return value

    # The CSV leaves these empty, so the README must not give them a value.
    for name in ("What's new in this version", "Additional system requirements"):
        if not re.match(r"Empty\b", cell(name)):
            raise ListingError(f"{rel(path)}, {name} must start with Empty: the CSV leaves it empty")

    def image(name):
        files = re.findall(r"`([^`]+\.png)`", cell(name))
        if len(files) != 1:
            raise ListingError(f"{rel(path)}, {name} must name one PNG in backticks")
        image = path.parent / files[0]
        size = re.search(r"(\d+)×(\d+)", cell(name))
        if size and png_size(image) != (int(size.group(1)), int(size.group(2))):
            width, height = png_size(image)
            raise ListingError(f"{rel(image)} is {width}×{height}, and {rel(path)} says {size.group()}")
        return image

    screenshots = re.findall(r"`([^`/]+\.png)`", cell("Screenshots"))
    named = re.findall(r"[^\s`,]+\.png", cell("Screenshots"))
    if not screenshots or len(named) != len(screenshots):
        raise ListingError(f"{rel(path)}, Screenshots must name every PNG in backticks: {cell('Screenshots')}")
    if len(set(screenshots)) != len(screenshots):
        raise ListingError(f"{rel(path)}, Screenshots names a PNG twice: {cell('Screenshots')}")
    return Shared(
        product_name=text("Product name"),
        copyright=text("Copyright and trademark info"),
        developed_by=text("Developed by"),
        box_art=image("1:1 box art"),
        poster_art=image("2:3 poster art"),
        screenshots=screenshots,
    )


@dataclass
class Listings:
    shared: Shared
    by_language: dict  # language -> Listing
    screenshots: dict  # language -> its screenshots' files, in the order the listing shows them


def read_listings(here=HERE, root=ROOT):
    """Reads and checks the text and the images of every language."""
    shared = read_shared(here / "README.md")
    check_image(shared.box_art, "box art")
    check_image(shared.poster_art, "poster art")
    by_language, screenshots = {}, {}
    for lang in LANGUAGES:
        by_language[lang] = read_listing(here / f"{lang}.md", root)
        screenshots[lang] = [by_language[lang].screenshots / name for name in shared.screenshots]
        for path in screenshots[lang]:
            check_image(path, "a screenshot")
    return Listings(shared, by_language, screenshots)


def png_size(path):
    if not path.is_file():
        raise ListingError(f"{rel(path)} is missing")
    if path.stat().st_size > MAX_IMAGE_BYTES:
        raise ListingError(f"{rel(path)} is larger than the 50 MB the Store takes")
    data = path.read_bytes()
    if not data.startswith(PNG_SIGNATURE) or data[12:16] != b"IHDR":
        raise ListingError(f"{rel(path)} is not a PNG")
    # Walks the chunks up to IEND and checks each CRC, so that a cut-off or damaged file fails here
    # rather than in Partner Center.
    position = len(PNG_SIGNATURE)
    while True:
        if position + 12 > len(data):
            raise ListingError(f"{rel(path)} is cut off before its end")
        length, kind = struct.unpack(">I4s", data[position : position + 8])
        end = position + 12 + length
        if end > len(data):
            raise ListingError(f"{rel(path)} is cut off in its {kind.decode('latin-1')} chunk")
        if zlib.crc32(data[position + 4 : end - 4]) != struct.unpack(">I", data[end - 4 : end])[0]:
            raise ListingError(f"{rel(path)} is damaged: its {kind.decode('latin-1')} chunk fails its CRC")
        position = end
        if kind == b"IEND":
            break
    if position != len(data):
        raise ListingError(f"{rel(path)} has data after its end")
    return struct.unpack(">II", data[16:24])


def check_image(path, kind):
    width, height = png_size(path)
    if kind == "box art":
        allowed = (width, height) in BOX_ART_SIZES
    elif kind == "poster art":
        allowed = (width, height) in POSTER_ART_SIZES
    else:
        long, short = max(width, height), min(width, height)
        allowed = SCREENSHOT_MIN[0] <= long <= SCREENSHOT_MAX[0] and SCREENSHOT_MIN[1] <= short <= SCREENSHOT_MAX[1]
    if not allowed:
        raise ListingError(f"{rel(path)} is {width}×{height}, a size the Store doesn't take for {kind}")


def read_template(path):
    if not path.is_file():
        raise ListingError(f"{rel(path)} is missing")
    with path.open(encoding="utf-8-sig", newline="") as file:
        rows = list(csv.reader(file))
    if not rows or rows[0][:2] != ["Field", "Type"]:
        raise ListingError(f"{rel(path)} must start with the columns Field and Type")
    header = rows[0]
    unknown = [name for name in header[2:] if name not in COLUMNS]
    if unknown:
        raise ListingError(f"{rel(path)} has a language column this script doesn't know: {unknown[0]}")
    missing = [lang for lang in LANGUAGES if lang not in [COLUMNS[name] for name in header[2:]]]
    if missing:
        raise ListingError(f"{rel(path)} has no column for {missing[0]}")
    fields = []
    for number, row in enumerate(rows[1:], 2):
        if len(row) != len(header):
            raise ListingError(f"{rel(path)}:{number} has {len(row)} cells, and the header {len(header)}")
        if any(row[2:]):
            raise ListingError(f"{rel(path)}:{number} has a value: the template must be an empty export")
        if row[0] in [field for field, _ in fields]:
            raise ListingError(f"{rel(path)}:{number} repeats the field {row[0]}")
        fields.append((row[0], row[1]))
    return header, fields


def numbered(fields, prefix, items, where):
    slots = [field for field, _ in fields if re.fullmatch(rf"{prefix}\d+", field)]
    if len(items) > len(slots):
        raise ListingError(f"{where} has {len(items)} items, and the template has room for {len(slots)}")
    return {f"{prefix}{number}": item for number, item in enumerate(items, 1)}


@dataclass
class Build:
    csv: bytes
    images: dict  # file name in the folder -> source file


def build(here=HERE, root=ROOT):
    header, fields = read_template(here / "template.csv")
    listings = read_listings(here, root)
    shared = listings.shared
    images = {shared.box_art.name: shared.box_art, shared.poster_art.name: shared.poster_art}
    values = {}
    for lang in LANGUAGES:
        path = here / f"{lang}.md"
        listing = listings.by_language[lang]
        screenshots = []
        for source in listings.screenshots[lang]:
            screenshots.append(f"{lang}-{source.name}")
            images[screenshots[-1]] = source
        values[lang] = {
            "ProductName": shared.product_name,
            "Description": "\n\n".join(listing.description),
            "ShortDescription": listing.short_description,
            **numbered(fields, "ProductFeatures", listing.features, f"{rel(path)}, Product features"),
            **numbered(fields, "SearchTerms", listing.keywords, f"{rel(path)}, Keywords"),
            "Applicable license terms": listing.license_terms,
            "Copyright": shared.copyright,
            "DevelopedBy": shared.developed_by,
            "StoreLogos1": shared.box_art.name,
            "StoreLogos2": shared.poster_art.name,
            **numbered(fields, "Screenshots", screenshots, f"{rel(here / 'README.md')}, Screenshots"),
        }
    names = {field for field, _ in fields}
    for lang, filled in values.items():
        for field in filled:
            if field not in names:
                raise ListingError(f"template.csv has no {field} field for {lang}")
    if len(images) != 2 + len(LANGUAGES) * len(shared.screenshots):
        raise ListingError("Two images would get the same file name in the folder")

    rows = [header] + [[field, kind, *(values[COLUMNS[name]].get(field, "") for name in header[2:])] for field, kind in fields]
    data = encode(rows)
    if list(csv.reader(io.StringIO(data.decode("utf-8-sig"), newline=""))) != rows:
        raise ListingError("Hatoba.csv doesn't read back as the rows it was written from")
    return Build(csv=data, images=images)


def encode(rows):
    """Writes CSV as Partner Center's export is: UTF-8 with a BOM, LF, and no line break after the last row."""
    buffer = io.StringIO()
    csv.writer(buffer, lineterminator="\n").writerows(rows)
    return buffer.getvalue()[:-1].encode("utf-8-sig")


def earlier_build(out):
    """The files of an earlier build in `out`, Hatoba.csv and the images it names, or None."""
    try:
        with (out / CSV_NAME).open(encoding="utf-8-sig", newline="") as file:
            rows = list(csv.reader(file))
    except (OSError, UnicodeDecodeError, csv.Error):
        return None
    return {CSV_NAME} | {cell for row in rows[1:] if row and IMAGE_FIELD.fullmatch(row[0]) for cell in row[2:] if cell}


def write(result, out, here=HERE):
    out = out.resolve()
    sources = {here.resolve()} | {path.resolve().parent for path in result.images.values()}
    if out in sources:
        raise ListingError(f"{rel(out)} holds the listing's sources: choose another folder")
    if out.exists():
        if not out.is_dir():
            raise ListingError(f"{rel(out)} is not a folder")
        # Replaces only an earlier build: a folder of a Hatoba.csv and the images it names, and nothing else.
        entries = list(out.iterdir())
        ours = earlier_build(out) if entries else set()
        others = [entry.name for entry in entries if not (ours and entry.name in ours and entry.is_file())]
        if others:
            raise ListingError(f"{rel(out)} holds {others[0]}, which no earlier build wrote: choose an empty folder")
    out.parent.mkdir(parents=True, exist_ok=True)
    # The new folder is complete before it takes the place of the old one.
    staging = Path(tempfile.mkdtemp(prefix=f".{out.name}-", dir=out.parent))
    old = staging.with_name(f"{staging.name}-old")
    try:
        (staging / CSV_NAME).write_bytes(result.csv)
        for name, source in result.images.items():
            shutil.copyfile(source, staging / name)
        if out.exists():
            out.rename(old)
            try:
                staging.rename(out)
            except OSError:
                old.rename(out)
                raise
            shutil.rmtree(old)
        else:
            staging.rename(out)
    finally:
        if staging.exists():
            shutil.rmtree(staging)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=HERE / "out" / "HatobaStore")
    ap.add_argument("--check", action="store_true", help="check the sources without writing anything")
    args = ap.parse_args(argv)
    # A console in a legacy code page, such as GBK on Chinese Windows, lacks characters of the listing.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    try:
        result = build()
        if not args.check:
            write(result, args.out)
    except ListingError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    count = len(result.images)
    print(f"Checked {CSV_NAME} and {count} images" if args.check else f"Wrote {CSV_NAME} and {count} images to {rel(args.out)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
