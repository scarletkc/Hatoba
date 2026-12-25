"""Bring Hatoba's Microsoft Store submission up to date and submit it for certification.

usage: python packaging/microsoft-store/submit.py {check,draft,submit} --package-url URL

Compares the draft submission in Partner Center with URL and with the text and images of this
folder, which build.py reads and checks. check lists the differences and changes nothing. draft
writes them to the draft and reads the draft back. submit then submits the draft for certification.
While an earlier submission is in certification, all three leave the draft as it is.

The Microsoft Entra application, the seller and the product come from the environment:
MSSTORE_TENANT_ID, MSSTORE_CLIENT_ID, MSSTORE_CLIENT_SECRET, MSSTORE_SELLER_ID and
MSSTORE_PRODUCT_ID.
"""
import argparse
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass

import build

API = "https://api.store.microsoft.com"
LOGIN = "https://login.microsoftonline.com"
SETTINGS = ("MSSTORE_TENANT_ID", "MSSTORE_CLIENT_ID", "MSSTORE_CLIENT_SECRET", "MSSTORE_SELLER_ID", "MSSTORE_PRODUCT_ID")
MODES = ("check", "draft", "submit")
# The submission API's names for the languages of the listings.
LANGUAGE_CODES = {"en": "en", "zh-CN": "zh-hans", "zh-TW": "zh-hant", "ja": "ja"}
# A listing's images as the API returns them, and what a request for upload URLs calls each kind.
IMAGE_KINDS = {"storeLogos": "Logo", "screenshots": "Screenshot"}
# The code of the error in a draft's status after Partner Center refused its package.
PACKAGE_REFUSED = "packageuploaderror"
# The code of the error when Partner Center doesn't know an image that was just uploaded.
IMAGE_UNKNOWN = "invalidasset"
ATTEMPTS = 4
RETRY_SECONDS = 15
IMAGE_RETRY_SECONDS = 60
POLL_SECONDS = 10
# Partner Center downloads and scans the installer before the draft is ready again.
READY_SECONDS = 45 * 60
TIMEOUT_SECONDS = 120


class StoreError(Exception):
    """The Store refused a request, or its draft is not what this script wrote."""

    def __init__(self, message, codes=()):
        super().__init__(message)
        self.codes = set(codes)


class InCertification(Exception):
    """A submission is in certification, and the Store takes no changes until it is through."""


@dataclass
class Wanted:
    package_url: str
    text: dict  # language code -> the listing fields that this folder decides
    images: dict  # language code -> image kind -> files, in the order the listing shows them


@dataclass
class Draft:
    package: dict
    metadata: dict  # the listings, properties and availability, as the API returns them
    images: dict  # language code -> image kind -> the images' entries, in the listing's order


@dataclass
class Differences:
    package: bool
    text: dict  # language code -> the fields that differ
    images: dict  # language code -> the image kinds that differ
    # Partner Center refused the draft's package after an earlier run committed it.
    refused: bool = False

    def __bool__(self):
        return self.package or self.refused or bool(self.text) or bool(self.images)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def send(method, url, headers, body=None):
    request = urllib.request.Request(url, data=body, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response:
            return response.status, response.headers, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()


def parse(data):
    try:
        answer = json.loads(data)
    except ValueError:
        return {}
    return answer if isinstance(answer, dict) else {}


def error_text(errors):
    return "; ".join(f"{error.get('code')} ({error.get('target')}): {error.get('message')}" for error in errors)


class Store:
    """The submission API for Hatoba's product, and the plain requests around it."""

    def __init__(self, settings, send=send, sleep=time.sleep, clock=time.monotonic, say=print):
        self.settings, self.send, self.sleep, self.clock, self.say = settings, send, sleep, clock, say
        self.token = None
        self.fetched = {}
        self.noted = None

    def request(self, what, method, url, headers, body=None):
        """Sends a request again only where that is safe: when the rate limit turned it away, and when a GET failed.

        `what` names the request in errors, since a URL can hold the product's ID or an upload's signature.
        """
        for attempt in range(1, ATTEMPTS + 1):
            try:
                status, answered, data = self.send(method, url, headers, body)
            except OSError as error:
                if method == "GET" and attempt < ATTEMPTS:
                    self.sleep(RETRY_SECONDS)
                    continue
                raise StoreError(f"{what} failed: {getattr(error, 'reason', error)}") from None
            again = status == 429 or (method == "GET" and status >= 500)
            if not again or attempt == ATTEMPTS:
                return status, data
            wait = answered.get("Retry-After", "")
            self.sleep(min(int(wait), 120) if wait.isdigit() else RETRY_SECONDS)

    def sign_in(self):
        form = {
            "grant_type": "client_credentials",
            "client_id": self.settings["MSSTORE_CLIENT_ID"],
            "client_secret": self.settings["MSSTORE_CLIENT_SECRET"],
            "scope": f"{API}/.default",
        }
        url = f"{LOGIN}/{self.settings['MSSTORE_TENANT_ID']}/oauth2/v2.0/token"
        headers = {"Content-Type": "application/x-www-form-urlencoded"}
        status, data = self.request("Signing in to Microsoft Entra", "POST", url, headers, urllib.parse.urlencode(form).encode())
        answer = parse(data)
        if status != 200 or not answer.get("access_token"):
            reason = answer.get("error_description") or answer.get("error") or "no token in the answer"
            raise StoreError(f"Signing in to Microsoft Entra failed with HTTP {status}: {reason}")
        return answer["access_token"]

    def api(self, method, path, body=None):
        """Calls the submission API for the product and returns its answer, or raises when it failed."""
        headers = {"X-Seller-Account-Id": self.settings["MSSTORE_SELLER_ID"]}
        data = None
        if method != "GET":
            headers["Content-Type"] = "application/json"
            data = b"" if body is None else json.dumps(body).encode()
        what = f"{method} {path.partition('?')[0]}"
        url = f"{API}/submission/v1/product/{self.settings['MSSTORE_PRODUCT_ID']}{path}"
        # A token lasts an hour, which the wait for a package can use up: a refused one is replaced once.
        for fresh in (False, True):
            if self.token is None or fresh:
                self.token = self.sign_in()
            headers["Authorization"] = f"Bearer {self.token}"
            status, raw = self.request(what, method, url, headers, data)
            if status != 401:
                break
        answer = parse(raw)
        errors = answer.get("errors") or []
        data = answer.get("responseData") or {}
        # The answer to a submission that the Store took can name the new one in both fields.
        if data.get("ongoingSubmissionId") and not data.get("submissionId"):
            raise InCertification(data["ongoingSubmissionId"])
        if status >= 400 or not answer.get("isSuccess"):
            raise StoreError(f"{what} failed with HTTP {status}: {error_text(errors) or 'no reason given'}", [error.get("code") for error in errors])
        note = f"- {what} answered with: {error_text(errors)}" if errors else None
        # Said once, not at every poll of the draft's status.
        if note and note != self.noted:
            self.say(note)
        self.noted = note or self.noted
        return answer

    def get(self, path):
        return self.api("GET", path).get("responseData") or {}

    def wait_until_ready(self, refused_package_stops=True):
        """Waits until the draft takes changes or a submission. Raises InCertification while a submission is in certification.

        Returns False, without waiting, for a package that Partner Center refused when that doesn't stop the run.
        """
        deadline = self.clock() + READY_SECONDS
        while True:
            answer = self.api("GET", "/status")
            errors = answer.get("errors") or []
            refused = [error for error in errors if error.get("code") == PACKAGE_REFUSED]
            # Other errors about the package come and go while Partner Center downloads and scans it.
            fatal = [error for error in errors if error not in refused and error.get("target") != "packages" and error.get("code") != "warning"]
            if fatal or (refused and refused_package_stops):
                raise StoreError(f"Partner Center refuses the draft: {error_text(refused + fatal)}")
            if refused:
                return False
            if (answer.get("responseData") or {}).get("isReady"):
                return True
            if self.clock() >= deadline:
                raise StoreError(f"The draft was not ready after {READY_SECONDS // 60} minutes")
            self.sleep(POLL_SECONDS)

    def fetch(self, url, what):
        """The bytes at a public URL, read once. An image that was just committed can take a moment to appear."""
        if url not in self.fetched:
            for attempt in range(1, ATTEMPTS + 1):
                status, data = self.request(what, "GET", url, {})
                if status == 200:
                    break
                if attempt == ATTEMPTS:
                    raise StoreError(f"{what} failed with HTTP {status}")
                self.sleep(RETRY_SECONDS)
            self.fetched[url] = data
        return self.fetched[url]

    def upload(self, slot, file):
        headers = {"Content-Type": "image/png", "x-ms-blob-type": "BlockBlob"}
        headers.update({name: value for name, value in (slot.get("httpHeaders") or {}).items() if value})
        what = f"Uploading {file.name}"
        status, _ = self.request(what, slot.get("httpMethod") or "PUT", slot["primaryAssetUploadUrl"], headers, file.read_bytes())
        if not 200 <= status < 300:
            raise StoreError(f"{what} failed with HTTP {status}")

    def submit(self):
        submission = (self.api("POST", "/submit").get("responseData") or {}).get("submissionId")
        if not submission:
            raise StoreError("POST /submit answered without a submission")
        return submission


def read_settings(environ):
    missing = [name for name in SETTINGS if not environ.get(name)]
    if missing:
        raise StoreError(f"Set {', '.join(missing)} in the environment")
    return {name: environ[name] for name in SETTINGS}


def read_wanted(package_url, here=build.HERE, root=build.ROOT):
    listings = build.read_listings(here, root)
    shared = listings.shared
    text, images = {}, {}
    for lang, code in LANGUAGE_CODES.items():
        listing = listings.by_language[lang]
        text[code] = {
            "description": "\n\n".join(listing.description),
            "shortDescription": listing.short_description,
            "productFeatures": listing.features,
            "searchTerms": listing.keywords,
            "additionalLicenseTerms": listing.license_terms,
            "copyright": shared.copyright,
            "developedBy": shared.developed_by,
        }
        images[code] = {"storeLogos": [shared.box_art, shared.poster_art], "screenshots": listings.screenshots[lang]}
    return Wanted(package_url, text, images)


def read_draft(store):
    packages = store.get("/packages").get("packages") or []
    if len(packages) != 1:
        raise StoreError(f"The draft has {len(packages)} packages, and this script sets the URL of one")
    metadata = store.get("/metadata?includelanguagelist=true")
    assets = store.get("/listings/assets").get("listingAssets") or []
    images = {entry["language"]: {kind: entry.get(kind) or [] for kind in IMAGE_KINDS} for entry in assets}
    return Draft(packages[0], metadata, images)


def listings_of(draft, wanted):
    """The draft's listings by language code. Adding or removing a language is left to Partner Center."""
    listings = {listing["language"]: listing for listing in draft.metadata.get("listings") or []}
    if set(listings) != set(wanted.text) or set(draft.images) != set(wanted.text):
        raise StoreError(
            f"The draft has text in {sorted(listings)} and images in {sorted(draft.images)}, and this folder has {sorted(wanted.text)}: "
            "add or remove the language in Partner Center"
        )
    return listings


def file_digests(files):
    return [sha256(file.read_bytes()) for file in files]


def draft_digests(store, entries):
    return [sha256(store.fetch(entry["assetUrl"], "Reading an image of the draft")) for entry in entries]


def compare(store, draft, wanted, refused=False):
    listings = listings_of(draft, wanted)
    text, images = {}, {}
    for code, fields in wanted.text.items():
        differing = [name for name, value in fields.items() if listings[code].get(name) != value]
        if differing:
            text[code] = differing
    for code, kinds in wanted.images.items():
        differing = [kind for kind, files in kinds.items() if file_digests(files) != draft_digests(store, draft.images[code][kind])]
        if differing:
            images[code] = differing
    return Differences(draft.package.get("packageUrl") != wanted.package_url, text, images, refused)


def report(differences, draft, wanted, say):
    if not differences:
        say("- The draft already has this package URL, text and images.")
    if differences.package:
        say(f"- Package URL: from {draft.package.get('packageUrl')} to {wanted.package_url}")
    if differences.refused:
        say("- Package: Partner Center refused the one in the draft, so a package is committed again.")
    for code, fields in differences.text.items():
        say(f"- Text in {code}: {', '.join(fields)}")
    for code, kinds in differences.images.items():
        say(f"- Images in {code}: {', '.join(kinds)}")


def write_images(store, code, held, files_by_kind):
    """Uploads the images the draft lacks and sets each kind's list, which keeps the entries of the images it has."""
    by_digest = {kind: dict(zip(draft_digests(store, held[kind]), held[kind])) for kind in IMAGE_KINDS}
    new = {kind: [file for file in files_by_kind[kind] if sha256(file.read_bytes()) not in by_digest[kind]] for kind in IMAGE_KINDS}
    slots = {kind: [] for kind in IMAGE_KINDS}
    if any(new.values()):
        counts = {name: len(new[kind]) for kind, name in IMAGE_KINDS.items()}
        answer = store.api("POST", "/listings/assets/create", {"language": code, "createAssetRequest": counts})
        created = (answer.get("responseData") or {}).get("listingAssets") or {}
        slots = {kind: list(created.get(kind) or []) for kind in IMAGE_KINDS}
    listing = {"language": code}
    for kind in IMAGE_KINDS:
        if len(slots[kind]) != len(new[kind]):
            raise StoreError(f"The Store gave {len(slots[kind])} upload URLs for the {len(new[kind])} new {kind} of {code}")
        listing[kind] = []
        for file in files_by_kind[kind]:
            entry = by_digest[kind].get(sha256(file.read_bytes()))
            if entry is None:
                slot = slots[kind].pop(0)
                store.upload(slot, file)
                entry = {"id": slot["id"], "assetUrl": slot["primaryAssetUploadUrl"]}
            listing[kind].append({"id": entry["id"], "assetUrl": entry["assetUrl"]})
    store.api("PUT", "/listings/assets/commit", {"listingAssets": listing})


def write(store, draft, wanted, differences):
    """Writes the differences, and waits after each change: the draft takes the next one only when it is ready again."""
    listings = listings_of(draft, wanted)
    # First: a package that Partner Center refuses stops the run before the listing changes, and
    # the waits after the listing's changes stop on a package that it refused earlier.
    if differences.package or differences.refused:
        if differences.package:
            store.api("PATCH", f"/packages/{draft.package['packageId']}", {"packageUrl": wanted.package_url})
        store.api("POST", "/packages/commit")
        store.say("- Committed the package. Waiting for Partner Center to download and scan it.")
        store.wait_until_ready()
    for code in differences.text:
        # The update replaces the language's whole listing, so it carries the fields this folder leaves alone too.
        store.api("PUT", "/metadata", {"listings": {**listings[code], **wanted.text[code]}})
        store.wait_until_ready()
        store.say(f"- Wrote the text in {code}.")
    for code in differences.images:
        for attempt in range(1, ATTEMPTS + 1):
            try:
                write_images(store, code, draft.images[code], wanted.images[code])
                break
            except StoreError as error:
                if error.codes != {IMAGE_UNKNOWN} or attempt == ATTEMPTS:
                    raise
            # Partner Center refused v0.9.3's screenshots right after their upload, and took them from a
            # new run minutes later. Why is not known, so this does what that run did: it uploads
            # the images again instead of only committing them again.
            store.say(f"- Partner Center doesn't know the images just uploaded in {code}. Uploading them again in {IMAGE_RETRY_SECONDS} seconds.")
            store.sleep(IMAGE_RETRY_SECONDS)
        store.wait_until_ready()
        store.say(f"- Wrote the images in {code}.")


def shown(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def differing_keys(before, after, skip=()):
    return sorted(key for key in set(before) | set(after) if key not in skip and before.get(key) != after.get(key))


def verify(store, before, wanted):
    """Reads the draft back: it must hold what this folder decides, and everything else as it was.

    The API's write calls can't be tried without changing the draft, so this is what keeps a
    surprise in them out of a submission. It names what differs. It shows the values only of the
    package, which a run's log is the one place to read: the rest includes the publisher's
    contact details.
    """
    after = read_draft(store)
    listings_before, listings_after = listings_of(before, wanted), listings_of(after, wanted)
    wrong = []
    if after.package.get("packageUrl") != wanted.package_url:
        wrong.append("the package URL")
    # Partner Center gives a package a new ID when it changes.
    wrong += [
        f"the package's {key} (was {shown(before.package.get(key))}, is {shown(after.package.get(key))})"
        for key in differing_keys(before.package, after.package, ("packageUrl", "packageId"))
    ]
    for module in ("availability", "properties"):
        wrong += [f"{module}.{key}" for key in differing_keys(before.metadata.get(module) or {}, after.metadata.get(module) or {})]
    for code, fields in wanted.text.items():
        wrong += [f"{name} in {code}" for name, value in fields.items() if listings_after[code].get(name) != value]
        wrong += [f"{key} in {code}" for key in differing_keys(listings_before[code], listings_after[code], fields)]
        wrong += [f"{kind} in {code}" for kind, files in wanted.images[code].items() if file_digests(files) != draft_digests(store, after.images[code][kind])]
    if wrong:
        raise StoreError(f"The draft is not what was written, so it is not submitted. Differing: {', '.join(wrong)}")


def run(mode, wanted, store):
    say = store.say
    refused = not store.wait_until_ready(refused_package_stops=False)
    draft = read_draft(store)
    differences = compare(store, draft, wanted, refused)
    report(differences, draft, wanted, say)
    if mode == "check":
        return
    if differences:
        write(store, draft, wanted, differences)
        verify(store, draft, wanted)
        say("- The draft reads back as written.")
    if mode == "draft":
        return
    # Also when this run wrote nothing: the API doesn't say whether the draft holds changes that an
    # earlier run wrote and didn't submit.
    say(f"- Submitted for certification as submission {store.submit()}.")


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=MODES)
    ap.add_argument("--package-url", required=True, help="where the Store downloads the installer from, without a redirect")
    args = ap.parse_args(argv)
    # A console in a legacy code page, such as GBK on Chinese Windows, lacks characters of the listing.
    # Each line is written as it is said, so that a run shows where it is while it waits.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace", line_buffering=True)
    try:
        if not args.package_url.startswith("https://"):
            raise StoreError(f"The package URL must start with https://: {args.package_url}")
        run(args.mode, read_wanted(args.package_url), Store(read_settings(os.environ)))
    except InCertification as ongoing:
        print(f"- Submission {ongoing} is in certification. The Store takes no changes until it is through, so the draft is left as it is.")
    except (build.ListingError, StoreError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
