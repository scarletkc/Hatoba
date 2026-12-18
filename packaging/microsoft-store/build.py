"""Read and check the text and images of Hatoba's Store listing.

usage: python packaging/microsoft-store/build.py

Takes the text from en.md, zh-CN.md, zh-TW.md, ja.md and README.md, and the images that README.md
and each language's Screenshots section name. submit.py sends what this reads to the Store. Run by
itself, this script checks all of it and changes nothing.
"""
import re
import struct
import sys
import zlib
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LANGUAGES = ("en", "zh-CN", "zh-TW", "ja")

# Limits of an EXE app's listing, from Partner Center's form and Microsoft's "Add and edit Store
# listing info" and "Screenshots and images" pages. How many features, search terms and
# screenshots fit is how many numbered fields Partner Center's export of a listing has for each.
MAX_FEATURES = 20
MAX_SEARCH_TERMS = 7
MAX_SCREENSHOTS = 10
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
LIST_ITEM = re.compile(r"^(\d+)\. (\S.*)$")
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


class ListingError(Exception):
    """A problem in the listing's sources. Nothing is sent to the Store while one exists."""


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

    def at_most_items(items, limit, name):
        if len(items) > limit:
            raise ListingError(f"{where(name)} has {len(items)} items, more than the {limit} the Store takes")

    at_most_items(listing.features, MAX_FEATURES, "Product features")
    at_most_items(listing.keywords, MAX_SEARCH_TERMS, "Keywords")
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

    # Nothing sends these to the Store, so the README must not give them a value.
    for name in ("What's new in this version", "Additional system requirements"):
        if not re.match(r"Empty\b", cell(name)):
            raise ListingError(f"{rel(path)}, {name} must start with Empty: nothing sends it to the Store")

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
    if len(screenshots) > MAX_SCREENSHOTS:
        raise ListingError(f"{rel(path)}, Screenshots names {len(screenshots)} PNGs, more than the {MAX_SCREENSHOTS} the Store takes")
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


def main(here=HERE, root=ROOT):
    # A console in a legacy code page, such as GBK on Chinese Windows, lacks characters of the listing.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    try:
        listings = read_listings(here, root)
    except ListingError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    images = 2 + sum(len(files) for files in listings.screenshots.values())
    print(f"Checked the text of {len(listings.by_language)} languages and {images} images")
    return 0


if __name__ == "__main__":
    sys.exit(main())
