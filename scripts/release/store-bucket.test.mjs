import assert from "node:assert/strict";
import { test } from "node:test";
import { Undecided, main, offeredUrls, staleInstallers } from "./store-bucket.mjs";

const PUBLIC_URL = "https://dl.example";
const key = (version) => `v${version}/Hatoba_${version}_windows-x64-store-setup.exe`;
const url = (version) => `${PUBLIC_URL}/${key(version)}`;
const manifest = (...versions) => ({
  Data: {
    Versions: [
      { Installers: versions.flatMap((version) => [{ InstallerUrl: url(version) }, { InstallerUrl: url(version) }]) },
    ],
  },
});

function run(listing, read, args = [PUBLIC_URL, "v1.3.0"]) {
  const printed = { keys: [], warnings: [] };
  const log = { log: (line) => printed.keys.push(line), error: (line) => printed.warnings.push(line) };
  return main(args, JSON.stringify(listing), { read, sleep: async () => {}, log }).then(() => printed);
}

test("deletes the installers older than the offered one, except the newest of them", () => {
  const keys = ["1.0.0", "1.1.0", "1.1.1", "1.2.0", "1.3.0"].map(key);
  assert.deepEqual(staleInstallers(keys, [url("1.2.0")], PUBLIC_URL, "v1.3.0"), [key("1.0.0"), key("1.1.0")]);
  // Versions are compared as numbers, not as text.
  assert.deepEqual(
    staleInstallers(["0.8.9", "0.8.10", "0.9.0", "0.10.0"].map(key), [url("0.10.0")], PUBLIC_URL, "v0.10.0"),
    [key("0.8.9"), key("0.8.10")],
  );
});

test("deletes nothing while only one older installer is left", () => {
  assert.deepEqual(
    staleInstallers([key("1.1.0"), key("1.2.0"), key("1.3.0")], [url("1.2.0")], PUBLIC_URL, "v1.3.0"),
    [],
  );
  assert.deepEqual(staleInstallers([key("1.2.0")], [url("1.2.0")], PUBLIC_URL, "v1.2.0"), []);
});

test("leaves every object that is not a Store installer under its version", () => {
  const others = [
    "notes.txt",
    "v1.0.0/Hatoba_1.0.0_windows-x64-setup.exe",
    "v1.0.0/Hatoba_1.0.1_windows-x64-store-setup.exe",
    "1.0.0/Hatoba_1.0.0_windows-x64-store-setup.exe",
    "v1.0.0/extra/Hatoba_1.0.0_windows-x64-store-setup.exe",
  ];
  const keys = [...others, key("1.0.0"), key("1.1.0"), key("1.2.0")];
  assert.deepEqual(staleInstallers(keys, [url("1.2.0")], PUBLIC_URL, "v1.2.0"), [key("1.0.0")]);
});

test("keeps the installer of the run's tag", () => {
  const keys = ["1.0.0", "1.1.0", "1.2.0", "1.3.0"].map(key);
  assert.deepEqual(staleInstallers(keys, [url("1.3.0")], PUBLIC_URL, "v1.0.0"), [key("1.1.0")]);
});

test("the oldest package that the catalog names decides", () => {
  const keys = ["1.0.0", "1.1.0", "1.2.0", "1.3.0"].map(key);
  assert.deepEqual(staleInstallers(keys, [url("1.3.0"), url("1.2.0")], PUBLIC_URL, "v1.3.0"), [key("1.0.0")]);
});

test("names nothing when what the Store offers is not certain", () => {
  const keys = ["1.0.0", "1.1.0", "1.2.0"].map(key);
  const undecided = (urls, pattern, listing = keys) =>
    assert.throws(
      () => staleInstallers(listing, urls, PUBLIC_URL, "v1.2.0"),
      (error) => error instanceof Undecided && pattern.test(error.message),
    );
  undecided([], /names no package/);
  undecided(
    ["https://github.com/example/releases/download/v1.2.0/Hatoba_1.2.0_windows-x64-store-setup.exe"],
    /not a Store installer/,
  );
  undecided(
    [url("1.2.0"), `${PUBLIC_URL}/v1.2.0/Hatoba_1.2.0_windows-x64-setup.exe`],
    /not a Store installer under https:\/\/dl\.example\//,
  );
  undecided([url("1.2.0")], /lacks v1\.2\.0\/Hatoba_1\.2\.0_windows-x64-store-setup\.exe/, [
    key("1.0.0"),
    key("1.1.0"),
  ]);
});

test("reads the package URLs of the catalog's answer", () => {
  assert.deepEqual(offeredUrls(manifest("1.2.0")), [url("1.2.0")]);
  assert.deepEqual(offeredUrls({ Data: { Versions: [] } }), []);
  assert.deepEqual(offeredUrls({}), []);
});

test("prints the keys to delete", async () => {
  const keys = ["1.0.0", "1.1.0", "1.2.0", "1.3.0"].map(key);
  const printed = await run(keys, async () => manifest("1.2.0"), [`${PUBLIC_URL}/`, "v1.3.0"]);
  assert.deepEqual(printed, { keys: [key("1.0.0")], warnings: [] });
});

test("reads the catalog again after a failure, and warns when it stays unreadable", async () => {
  let calls = 0;
  const flaky = async () => {
    calls += 1;
    if (calls < 3) throw new Error("HTTP 503");
    return manifest("1.2.0");
  };
  const keys = ["1.0.0", "1.1.0", "1.2.0"].map(key);
  assert.deepEqual((await run(keys, flaky)).keys, [key("1.0.0")]);

  const down = async () => {
    throw new Error("HTTP 503");
  };
  assert.deepEqual(await run(keys, down), {
    keys: [],
    warnings: [
      "::warning::The Store's catalog could not be read: HTTP 503, so no installer is deleted from the bucket.",
    ],
  });
});

test("warns about an empty bucket and a catalog without Hatoba", async () => {
  const empty = await run(null, async () => manifest("1.2.0"));
  assert.deepEqual(empty.keys, []);
  assert.match(empty.warnings[0], /lacks v1\.2\.0\//);
  const missing = await run([key("1.2.0")], async () => ({ Data: null }));
  assert.match(missing.warnings[0], /^::warning::The Store's catalog names no package, so no installer is deleted/);
});

test("needs the bucket's public URL and the tag", async () => {
  await assert.rejects(
    run([], async () => manifest("1.2.0"), [PUBLIC_URL]),
    /Usage/,
  );
});
