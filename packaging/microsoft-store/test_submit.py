"""Tests for submit.py: python -m unittest discover -s packaging/microsoft-store

They run against PartnerCenter below, which answers the requests as Microsoft documents the
submission API and holds no real ID, URL or text of Hatoba's product.
"""
import contextlib
import copy
import io
import json
import unittest
import urllib.parse
from unittest import mock

import build
import submit
from test_build import Sources, fake_png

SETTINGS = {
    "MSSTORE_TENANT_ID": "tenant",
    "MSSTORE_CLIENT_ID": "client",
    "MSSTORE_CLIENT_SECRET": "client-secret",
    "MSSTORE_SELLER_ID": "42",
    "MSSTORE_PRODUCT_ID": "product",
}
PRODUCT = f"{submit.API}/submission/v1/product/product"
OLD_URL = "https://dl.example/v1/Hatoba_1_store.exe"
NEW_URL = "https://dl.example/v2/Hatoba_2_store.exe"
SIGNATURE = "sig=upload-signature"
WRITES = ("PUT", "PATCH", "POST")


def refused_package(reason):
    return {"code": "packageuploaderror", "target": "packages", "message": reason}


class PartnerCenter:
    """Microsoft's side: sign-in, the product's draft, and the hosts of its images."""

    def __init__(self):
        self.package = {
            "packageId": "100",
            "packageUrl": OLD_URL,
            "languages": list(submit.LANGUAGE_CODES.values()),
            "architectures": ["X64"],
            "installerParameters": "/S",
            "isSilentInstall": False,
            "packageType": "exe",
        }
        self.listings = {}
        self.images = {}
        self.properties = {"category": "DeveloperTools", "certificationNotes": "Notes for the testers", "supportContactInfo": "someone@example.com"}
        self.availability = {"markets": ["US", "JP"], "pricing": "FREE"}
        self.blobs = {}
        self.uploaded = {}
        self.ongoing = ""
        self.scans = 2  # polls of the status for which a new package keeps the draft busy
        self.busy = 0
        self.status_errors = []
        self.refused_urls = {}  # package URL -> why its scan fails
        self.submissions = []
        self.calls = []  # the method and path of every call to the submission API
        self.tokens = []
        self.seen_auth = set()  # the hosts that got an Authorization header
        self.fail = {}  # (method, path) -> the statuses to answer with first
        self.upload_status = 201
        self.next_id = 500
        self.now = 0.0
        self.slept = []
        # Ways in which the API could differ from its documentation.
        self.reset_properties_on_listing_update = False
        self.ignore_package_update = False
        self.damage_new_images = False
        self.lost_uploads = 0  # commits of images that find none of the new ones

    def sleep(self, seconds):
        self.slept.append(seconds)
        self.now += seconds

    def clock(self):
        return self.now

    def new_id(self):
        self.next_id += 1
        return str(self.next_id)

    def hold(self, data):
        """Adds an image to the image host and returns the draft's entry for it."""
        entry = {"id": self.new_id(), "imageSize": {"width": 1, "height": 1}}
        entry["assetUrl"] = f"https://images.example/{entry['id']}"
        self.blobs[entry["assetUrl"]] = data
        return entry

    def mirror(self, wanted):
        """Makes the draft's text and images those of a folder. The package stays at OLD_URL."""
        for code, fields in wanted.text.items():
            self.listings[code] = {"language": code, **copy.deepcopy(fields), "requirements": [{"minimumHardware": "A keyboard"}], "heroArts": [], "trailers": []}
            self.images[code] = {kind: [self.hold(file.read_bytes()) for file in files] for kind, files in wanted.images[code].items()}

    def writes(self):
        return [call for call in self.calls if call[0] in WRITES]

    def __call__(self, method, url, headers, body=None):
        host = urllib.parse.urlsplit(url).netloc
        if "Authorization" in headers:
            self.seen_auth.add(host)
        if url.startswith(submit.LOGIN):
            return self.sign_in(url, body)
        if host == "upload.example":
            return self.take_upload(method, url, headers, body)
        if url.startswith(PRODUCT):
            return self.api(method, url[len(PRODUCT) :], headers, json.loads(body) if body else None)
        if url in self.blobs:
            return 200, {}, self.blobs[url]
        return 404, {}, b""

    def sign_in(self, url, body):
        form = dict(urllib.parse.parse_qsl(body.decode()))
        expected = {"grant_type": "client_credentials", "client_id": "client", "client_secret": "client-secret", "scope": f"{submit.API}/.default"}
        if url != f"{submit.LOGIN}/tenant/oauth2/v2.0/token" or form != expected:
            return 401, {}, json.dumps({"error": "invalid_client", "error_description": "AADSTS7000215: Invalid client secret provided."}).encode()
        self.tokens.append(f"token-{len(self.tokens) + 1}")
        return 200, {}, json.dumps({"access_token": self.tokens[-1]}).encode()

    def take_upload(self, method, url, headers, body):
        if method != "PUT" or SIGNATURE not in url or headers.get("x-ms-blob-type") != "BlockBlob" or self.upload_status != 201:
            return 403 if self.upload_status == 201 else self.upload_status, {}, b""
        self.uploaded[url] = body
        return 201, {}, b""

    @staticmethod
    def answer(data=None, status=200, errors=()):
        envelope = {"isSuccess": status < 400, "responseData": data or {}}
        if errors:
            envelope["errors"] = list(errors)
        return status, {"Retry-After": "7"} if status == 429 else {}, json.dumps(envelope).encode()

    def refuse(self, status, code, message, target="request", data=None):
        return self.answer(data, status, [{"code": code, "message": message, "target": target}])

    def api(self, method, path, headers, body):
        if headers.get("Authorization") != f"Bearer {self.tokens[-1] if self.tokens else None}" or headers.get("X-Seller-Account-Id") != "42":
            return self.refuse(401, "authenticationfailed", "Missing or Invalid Token.", "authentication")
        self.calls.append((method, path))
        if self.fail.get((method, path)):
            return self.refuse(self.fail[(method, path)].pop(0), "servererror", "Try again")
        if self.ongoing and method in WRITES:
            return self.refuse(409, "conflict", "A submission is in progress.", "submission", {"ongoingSubmissionId": self.ongoing})
        route = getattr(self, f"{method.lower()}_{path.strip('/').partition('?')[0].replace('/', '_')}", None)
        if route is None and method == "PATCH" and path.startswith("/packages/"):
            return self.patch_package(path.rpartition("/")[2], body)
        return route(body) if route else self.refuse(404, "notfound", "No such API")

    def get_status(self, _):
        ready = self.busy == 0
        self.busy = max(0, self.busy - 1)
        data = {"isReady": ready and not self.status_errors}
        if self.ongoing:
            data["ongoingSubmissionId"] = self.ongoing
        return self.answer(data, errors=self.status_errors)

    def get_packages(self, _):
        return self.answer({"packages": [copy.deepcopy(self.package)]})

    def patch_package(self, package_id, body):
        if package_id != self.package["packageId"]:
            return self.refuse(404, "notfound", "No such package", "packages")
        if not self.ignore_package_update:
            self.package.update(body)
        return self.answer()

    def post_packages_commit(self, _):
        self.package["packageId"] = self.new_id()
        self.busy = self.scans
        # As Partner Center did to the return code of Hatoba's package that had no scenario.
        if "errorDetails" in self.package:
            self.package["errorDetails"] = [entry for entry in self.package["errorDetails"] if entry.get("errorScenario")]
        # The new scan's result replaces the last one's.
        reason = self.refused_urls.get(self.package["packageUrl"])
        self.status_errors = [refused_package(reason)] if reason else []
        return self.answer({"pollingUrl": "/status"})

    def get_metadata(self, _):
        listings = [copy.deepcopy(listing) for listing in self.listings.values()]
        languages = [{"language": code, "isComplete": True} for code in self.listings]
        return self.answer({"listings": listings, "listingLanguages": languages, "availability": copy.deepcopy(self.availability), "properties": copy.deepcopy(self.properties)})

    def put_metadata(self, body):
        listing = body["listings"]
        if listing["language"] not in self.listings:
            return self.refuse(400, "badrequest", "No such language", "listings")
        # A full update: a field the request leaves out goes back to its default.
        defaults = {"description": "", "shortDescription": "", "productFeatures": [], "searchTerms": [], "requirements": [], "heroArts": [], "trailers": []}
        self.listings[listing["language"]] = {**defaults, **copy.deepcopy(listing)}
        if self.reset_properties_on_listing_update:
            self.properties = {"category": "NotSet"}
        return self.answer()

    def get_listings_assets(self, _):
        return self.answer({"listingAssets": [{"language": code, **copy.deepcopy(kinds)} for code, kinds in self.images.items()]})

    def post_listings_assets_create(self, body):
        def slot():
            asset = self.new_id()
            return {
                "id": asset,
                "primaryAssetUploadUrl": f"https://upload.example/{asset}?{SIGNATURE}",
                "secondaryAssetUploadUrl": f"https://upload.example/{asset}-2?{SIGNATURE}",
                "httpMethod": "PUT",
                "httpHeaders": {"x-ms-blob-type": "BlockBlob", "Content-Length": ""},
            }

        counts = body["createAssetRequest"]
        slots = {kind: [slot() for _ in range(counts[name])] for kind, name in submit.IMAGE_KINDS.items()}
        return self.answer({"listingAssets": {"language": body["language"], **slots}})

    def put_listings_assets_commit(self, body):
        listing = body["listingAssets"]
        held = {entry["id"]: entry for entries in self.images[listing["language"]].values() for entry in entries}
        if self.lost_uploads:
            self.lost_uploads -= 1
            self.uploaded.clear()
        committed = {}
        for kind in submit.IMAGE_KINDS:
            committed[kind] = []
            for entry in listing[kind]:
                if set(entry) != {"id", "assetUrl"}:
                    return self.refuse(400, "badrequest", "An image takes an id and an assetUrl", "listings")
                if held.get(entry["id"], {}).get("assetUrl") == entry["assetUrl"]:
                    committed[kind].append(held[entry["id"]])
                elif entry["assetUrl"] in self.uploaded:
                    data = self.uploaded[entry["assetUrl"]]
                    committed[kind].append({**self.hold(data + b"damage" if self.damage_new_images else data), "id": entry["id"]})
                else:
                    return self.refuse(400, "invalidasset", "Asset with given details is not found.", "listings")
        self.images[listing["language"]] = committed
        return self.answer()

    def post_submit(self, _):
        self.submissions.append({"package": self.package["packageUrl"], "listings": copy.deepcopy(self.listings), "images": copy.deepcopy(self.images)})
        self.ongoing = f"submission-{len(self.submissions)}"
        return self.answer({"submissionId": self.ongoing, "pollingUrl": "/submission/status", "ongoingSubmissionId": ""})


class Submission(Sources):
    """A folder whose text and images the draft already has, and a release whose package it lacks."""

    def setUp(self):
        super().setUp()
        self.center = PartnerCenter()
        self.center.mirror(submit.read_wanted(NEW_URL, self.here, self.root))
        self.said = []

    def store(self):
        return submit.Store(SETTINGS, send=self.center, sleep=self.center.sleep, clock=self.center.clock, say=self.said.append)

    def run_mode(self, mode, url=NEW_URL):
        self.said.clear()
        submit.run(mode, submit.read_wanted(url, self.here, self.root), self.store())

    def assertStops(self, pattern, mode="submit"):
        with self.assertRaisesRegex(submit.StoreError, pattern) as raised:
            self.run_mode(mode)
        self.assertEqual(self.center.submissions, [])
        return str(raised.exception)

    def new_screenshot(self, lang="en", name="two.png"):
        fake_png(self.root / "shots" / lang / name, 2880, 1800, b"retaken")

    def draft_matches_the_folder(self, url=NEW_URL):
        wanted = submit.read_wanted(url, self.here, self.root)
        store = self.store()
        return not submit.compare(store, submit.read_draft(store), wanted)


class Check(Submission):
    def test_lists_the_differences_and_changes_nothing(self):
        self.edit("ja.md", "Short description in ja.", "A new short description.")
        self.new_screenshot("zh-TW")
        self.run_mode("check")
        self.assertEqual(
            self.said,
            [f"- Package URL: from {OLD_URL} to {NEW_URL}", "- Text in ja: shortDescription", "- Images in zh-hant: screenshots"],
        )
        self.assertEqual(self.center.writes(), [])
        self.assertEqual(self.center.uploaded, {})

    def test_a_draft_that_matches(self):
        self.run_mode("check", OLD_URL)
        self.assertEqual(self.said, ["- The draft already has this package URL, text and images."])

    def test_credentials_go_only_to_microsoft_entra_and_the_api(self):
        self.new_screenshot()
        self.run_mode("submit")
        self.assertEqual(self.center.seen_auth, {urllib.parse.urlsplit(submit.API).netloc})
        self.assertEqual(len(self.center.tokens), 1)


class WriteDraft(Submission):
    def test_sets_the_package_url_and_waits_for_the_scan(self):
        self.run_mode("draft")
        self.assertEqual(self.center.package["packageUrl"], NEW_URL)
        self.assertEqual(self.center.package["installerParameters"], "/S")
        self.assertEqual(self.center.writes(), [("PATCH", "/packages/100"), ("POST", "/packages/commit")])
        self.assertEqual(self.center.slept, [submit.POLL_SECONDS] * self.center.scans)
        self.assertEqual(self.said[-2:], ["- Committed the package. Waiting for Partner Center to download and scan it.", "- The draft reads back as written."])
        self.assertEqual(self.center.submissions, [])

    def test_writes_the_text_of_the_language_that_changed(self):
        self.edit("zh-CN.md", "3. Third feature", "3. Third feature\n4. A fourth one")
        before = copy.deepcopy(self.center.listings)
        self.run_mode("draft", OLD_URL)
        self.assertEqual(self.center.writes(), [("PUT", "/metadata")])
        listing = self.center.listings["zh-hans"]
        self.assertEqual(listing["productFeatures"][-1], "A fourth one")
        self.assertEqual(listing["requirements"], [{"minimumHardware": "A keyboard"}])
        self.assertEqual({code: self.center.listings[code] for code in before if code != "zh-hans"}, {code: before[code] for code in before if code != "zh-hans"})
        self.assertEqual(self.center.properties["certificationNotes"], "Notes for the testers")

    def test_uploads_only_the_image_that_changed(self):
        before = copy.deepcopy(self.center.images)
        self.new_screenshot("en", "two.png")
        self.run_mode("draft", OLD_URL)
        self.assertEqual(len(self.center.uploaded), 1)
        after = self.center.images["en"]
        self.assertEqual(after["storeLogos"], before["en"]["storeLogos"])
        self.assertEqual(after["screenshots"][0], before["en"]["screenshots"][0])
        self.assertEqual(self.center.blobs[after["screenshots"][1]["assetUrl"]], (self.root / "shots/en/two.png").read_bytes())
        self.assertEqual({code: self.center.images[code] for code in before if code != "en"}, {code: before[code] for code in before if code != "en"})

    def test_uploads_an_image_again_that_partner_center_lost(self):
        self.new_screenshot("en", "two.png")
        self.center.lost_uploads = 2
        self.run_mode("submit", OLD_URL)
        self.assertEqual(self.center.calls.count(("POST", "/listings/assets/create")), 3)
        self.assertEqual(self.center.slept.count(submit.IMAGE_RETRY_SECONDS), 2)
        screenshots = self.center.submissions[0]["images"]["en"]["screenshots"]
        self.assertEqual(self.center.blobs[screenshots[1]["assetUrl"]], (self.root / "shots/en/two.png").read_bytes())

    def test_stops_when_partner_center_keeps_losing_an_image(self):
        self.new_screenshot("en", "two.png")
        self.center.lost_uploads = submit.ATTEMPTS
        self.assertStops("PUT /listings/assets/commit failed with HTTP 400: invalidasset")
        self.assertEqual(self.center.calls.count(("PUT", "/listings/assets/commit")), submit.ATTEMPTS)

    def test_a_new_order_of_screenshots_uploads_nothing(self):
        before = copy.deepcopy(self.center.images["ja"]["screenshots"])
        self.edit("README.md", "`one.png` and `two.png`", "`two.png` and `one.png`")
        self.run_mode("draft", OLD_URL)
        self.assertEqual(self.center.uploaded, {})
        self.assertEqual(self.center.images["ja"]["screenshots"], before[::-1])

    def test_new_box_art_goes_to_every_language(self):
        fake_png(self.here / "box-art.png", 2160, 2160, b"redrawn")
        self.run_mode("draft", OLD_URL)
        self.assertEqual(len(self.center.uploaded), len(submit.LANGUAGE_CODES))
        self.assertTrue(self.draft_matches_the_folder(OLD_URL))

    def test_a_second_run_changes_nothing(self):
        self.edit("en.md", "Short description in en.", "Another one.")
        self.new_screenshot()
        self.run_mode("draft")
        self.assertTrue(self.draft_matches_the_folder())
        written = len(self.center.writes())
        self.run_mode("draft")
        self.assertEqual(len(self.center.writes()), written)
        self.assertEqual(self.said, ["- The draft already has this package URL, text and images."])


class Submit(Submission):
    def test_submits_what_it_wrote(self):
        self.edit("en.md", "Short description in en.", "Another one.")
        self.new_screenshot()
        self.run_mode("submit")
        (submission,) = self.center.submissions
        self.assertEqual(submission["package"], NEW_URL)
        self.assertEqual(submission["listings"]["en"]["shortDescription"], "Another one.")
        self.assertEqual(self.said[-1], "- Submitted for certification as submission submission-1.")
        self.assertEqual(self.center.writes()[-1], ("POST", "/submit"))

    def test_submits_a_draft_that_an_earlier_run_wrote(self):
        self.run_mode("draft")
        self.run_mode("submit")
        self.assertEqual(len(self.center.submissions), 1)

    def test_submits_a_change_to_the_listing_alone(self):
        self.edit("en.md", "Short description in en.", "Another one.")
        self.run_mode("draft", OLD_URL)
        self.run_mode("submit", OLD_URL)
        (submission,) = self.center.submissions
        self.assertEqual(submission["package"], OLD_URL)
        self.assertEqual(submission["listings"]["en"]["shortDescription"], "Another one.")

    def test_submits_again_after_a_submission_that_failed(self):
        self.center.fail[("POST", "/submit")] = [500]
        self.assertStops("POST /submit failed with HTTP 500")
        self.run_mode("submit")
        self.assertEqual(len(self.center.submissions), 1)

    def test_leaves_the_draft_while_a_submission_is_in_certification(self):
        self.center.ongoing = "submission-0"
        self.new_screenshot()
        for mode in submit.MODES:
            with self.subTest(mode), self.assertRaisesRegex(submit.InCertification, "submission-0"):
                self.run_mode(mode)
        self.assertEqual(self.center.writes(), [])

    def test_a_submission_that_started_meanwhile(self):
        store = self.store()
        self.center.ongoing = "submission-0"
        with self.assertRaisesRegex(submit.InCertification, "submission-0"):
            store.submit()


class Surprises(Submission):
    """Where the API doesn't do what its documentation says, the draft is not submitted."""

    def test_a_listing_update_that_changes_the_properties(self):
        self.center.reset_properties_on_listing_update = True
        self.edit("en.md", "Short description in en.", "Another one.")
        message = self.assertStops("not what was written.*properties.category, properties.certificationNotes, properties.supportContactInfo")
        self.assertNotIn("someone@example.com", message)
        self.assertNotIn("Notes for the testers", message)

    def test_a_package_url_that_did_not_take(self):
        self.center.ignore_package_update = True
        self.assertStops("not what was written.*the package URL")

    def test_shows_what_became_of_a_package_field(self):
        success = {"errorScenario": "installationSuccessful", "errorScenarioDetails": [{"errorValue": "0"}]}
        self.center.package["errorDetails"] = [success, {"errorScenarioDetails": [{"errorValue": "2"}]}]
        message = self.assertStops("not what was written")
        self.assertIn('the package\'s errorDetails (was [{"errorScenario":"installationSuccessful",', message)
        self.assertIn('{"errorScenarioDetails":[{"errorValue":"2"}]}], is [{"errorScenario":"installationSuccessful",', message)

    def test_an_image_that_reads_back_different(self):
        self.center.damage_new_images = True
        self.new_screenshot("ja")
        self.assertStops("not what was written.*screenshots in ja")

    def test_a_package_that_partner_center_refuses(self):
        self.center.refused_urls[NEW_URL] = "The URL redirects"
        self.edit("en.md", "Short description in en.", "Another one.")
        self.assertStops("refuses the draft: packageuploaderror \\(packages\\): The URL redirects")
        self.assertEqual(self.center.writes(), [("PATCH", "/packages/100"), ("POST", "/packages/commit")])

    def test_the_next_package_replaces_a_refused_one(self):
        self.center.status_errors = [refused_package("The URL redirects")]
        self.run_mode("submit")
        (submission,) = self.center.submissions
        self.assertEqual(submission["package"], NEW_URL)

    def test_commits_a_refused_package_again(self):
        self.center.status_errors = [refused_package("The download timed out")]
        self.run_mode("check", OLD_URL)
        self.assertEqual(
            self.said,
            [
                "- GET /status answered with: packageuploaderror (packages): The download timed out",
                "- Package: Partner Center refused the one in the draft, so a package is committed again.",
            ],
        )
        self.assertEqual(self.center.writes(), [])
        self.run_mode("submit", OLD_URL)
        self.assertEqual(self.center.writes(), [("POST", "/packages/commit"), ("POST", "/submit")])

    def test_a_draft_that_never_gets_ready(self):
        self.center.scans = 10**6
        self.assertStops("not ready after 45 minutes")
        self.assertLess(self.center.now, submit.READY_SECONDS + 2 * submit.POLL_SECONDS)

    def test_a_note_about_the_package_is_said_once(self):
        self.center.status_errors = [{"code": "warning", "target": "packages", "message": "Still scanning"}]
        store = self.store()
        store.api("GET", "/status")
        store.api("GET", "/status")
        self.assertEqual(self.said, ["- GET /status answered with: warning (packages): Still scanning"])

    def test_another_language_in_the_draft(self):
        self.center.listings["de"] = {"language": "de"}
        self.assertStops("add or remove the language in Partner Center")

    def test_two_packages(self):
        self.center.get_packages = lambda _: self.center.answer({"packages": [self.center.package, self.center.package]})
        self.assertStops("has 2 packages")


class Requests(Submission):
    def test_waits_as_long_as_the_rate_limit_asks(self):
        self.center.fail[("GET", "/status")] = [429]
        self.run_mode("check", OLD_URL)
        self.assertEqual(self.center.slept, [7])

    def test_reads_again_after_a_server_error(self):
        self.center.fail[("GET", "/packages")] = [503, 500]
        self.run_mode("check", OLD_URL)
        self.assertEqual(self.center.slept, [submit.RETRY_SECONDS] * 2)

    def test_does_not_repeat_a_write_that_failed(self):
        self.center.fail[("PATCH", "/packages/100")] = [500]
        self.assertStops("PATCH /packages/100 failed with HTTP 500: servererror \\(request\\): Try again")
        self.assertEqual(self.center.calls.count(("PATCH", "/packages/100")), 1)

    def test_signs_in_again_when_the_token_is_refused(self):
        store = self.store()
        store.get("/status")
        self.center.tokens.append("token-of-another-hour")
        store.get("/status")
        self.assertEqual(len(self.center.tokens), 3)

    def test_a_wrong_secret(self):
        store = submit.Store({**SETTINGS, "MSSTORE_CLIENT_SECRET": "old"}, send=self.center, sleep=self.center.sleep)
        with self.assertRaisesRegex(submit.StoreError, "Signing in to Microsoft Entra failed with HTTP 401: AADSTS7000215"):
            store.get("/status")

    def test_a_failed_upload_names_the_file_and_not_its_url(self):
        self.center.upload_status = 403
        self.new_screenshot()
        message = self.assertStops("Uploading two.png failed with HTTP 403")
        self.assertNotIn("upload.example", message)
        self.assertNotIn(SIGNATURE, message)

    def test_a_request_that_does_not_arrive(self):
        def unreachable(*_):
            raise OSError("no route to host")

        store = submit.Store(SETTINGS, send=unreachable, sleep=self.center.sleep)
        with self.assertRaisesRegex(submit.StoreError, "Signing in to Microsoft Entra failed: no route to host"):
            store.get("/status")


class CommandLine(Submission):
    def main(self, *argv, environ=SETTINGS):
        out, err = io.StringIO(), io.StringIO()
        real_store, real_wanted = submit.Store, submit.read_wanted

        def store(settings):
            return real_store(settings, send=self.center, sleep=self.center.sleep, clock=self.center.clock)

        with (
            mock.patch.object(submit, "Store", store),
            mock.patch.object(submit, "read_wanted", lambda url: real_wanted(url, self.here, self.root)),
            mock.patch.dict(submit.os.environ, environ, clear=True),
            contextlib.redirect_stdout(out),
            contextlib.redirect_stderr(err),
        ):
            code = submit.main(list(argv))
        return code, out.getvalue(), err.getvalue()

    def test_submits(self):
        code, out, err = self.main("submit", "--package-url", NEW_URL)
        self.assertEqual((code, err), (0, ""))
        self.assertIn("- Submitted for certification as submission submission-1.", out)

    def test_a_submission_in_certification_is_not_a_failure(self):
        self.center.ongoing = "submission-0"
        code, out, err = self.main("submit", "--package-url", NEW_URL)
        self.assertEqual((code, err), (0, ""))
        self.assertIn("Submission submission-0 is in certification", out)

    def test_names_the_missing_settings(self):
        environ = {name: value for name, value in SETTINGS.items() if "SECRET" not in name and "SELLER" not in name}
        code, _, err = self.main("check", "--package-url", NEW_URL, environ=environ)
        self.assertEqual(code, 1)
        self.assertEqual(err, "error: Set MSSTORE_CLIENT_SECRET, MSSTORE_SELLER_ID in the environment\n")

    def test_refuses_a_package_url_without_https(self):
        code, _, err = self.main("check", "--package-url", "http://dl.example/setup.exe")
        self.assertEqual(code, 1)
        self.assertIn("must start with https://", err)

    def test_reports_a_problem_in_the_listing(self):
        self.edit("en.md", "## Keywords", "## Search terms")
        code, _, err = self.main("check", "--package-url", NEW_URL)
        self.assertEqual(code, 1)
        self.assertIn("has a section that no field takes", err)
        self.assertEqual(self.center.calls, [])


class RealListing(unittest.TestCase):
    def test_every_language_has_a_code_and_fits_the_api(self):
        self.assertEqual(tuple(submit.LANGUAGE_CODES), build.LANGUAGES)
        wanted = submit.read_wanted(NEW_URL)
        self.assertEqual(set(wanted.text), set(submit.LANGUAGE_CODES.values()))
        for code in wanted.text:
            with self.subTest(code):
                self.assertLessEqual(len(wanted.text[code]["productFeatures"]), 20)
                self.assertLessEqual(len(wanted.text[code]["searchTerms"]), 7)
                self.assertEqual(len(wanted.images[code]["storeLogos"]), 2)
                self.assertTrue(1 <= len(wanted.images[code]["screenshots"]) <= 10)


if __name__ == "__main__":
    unittest.main()
