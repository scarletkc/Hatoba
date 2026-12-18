// Names the Store installers that the R2 bucket no longer needs. The Microsoft Store workflow
// (.github/workflows/microsoft-store.yml) lists the bucket, runs this, and deletes what it prints;
// docs/releasing.md describes the bucket.
import { pathToFileURL } from "node:url";
import { installerName } from "./installers.mjs";
import { VERSION, compareVersions } from "./version.mjs";

// The Store's public catalog, which winget reads too, names the package that the Store offers.
const CATALOG = "https://storeedgefd.dsx.mp.microsoft.com/v9.0/packageManifests/XPDP4VZV2PQK0L";
const ATTEMPTS = 3;
const RETRY_MS = 5000;

/** Says why nothing can be deleted: what the Store offers is not known for certain. */
export class Undecided extends Error {}

function installerKey(version) {
  return `v${version}/${installerName("store", version)}`;
}

/** The version whose Store installer a key of the bucket is, or null for any other object. */
function versionOfKey(key) {
  const version = key.split("/")[0].replace(/^v/, "");
  return VERSION.test(version) && key === installerKey(version) ? version : null;
}

/**
 * The keys to delete: the Store installers older than the one the Store offers, except the newest
 * of them and the one of this run's tag. The newest stays as a margin: it is usually the package
 * the Store offered before, which a client that read the catalog a moment earlier may still
 * download. After a release that the Store skipped or refused, it is that release's installer
 * instead: the bucket doesn't record which packages the Store offered. Every other object in the
 * bucket stays.
 */
export function staleInstallers(keys, offeredUrls, publicUrl, tag) {
  const base = `${publicUrl.replace(/\/+$/, "")}/`;
  const offered = offeredUrls.map((url) => (url.startsWith(base) ? versionOfKey(url.slice(base.length)) : null));
  if (offered.length === 0) throw new Undecided("The Store's catalog names no package");
  if (offered.includes(null)) {
    throw new Undecided(`The Store's catalog names a package that is not a Store installer under ${base}`);
  }
  const oldestOffered = offered.sort(compareVersions)[0];
  const held = keys.map(versionOfKey).filter((version) => version !== null);
  // A listing without the installer that the Store offers is not the listing of this bucket.
  if (!held.includes(oldestOffered)) {
    throw new Undecided(`The bucket's listing lacks ${installerKey(oldestOffered)}, which the Store offers`);
  }
  const older = held.filter((version) => compareVersions(version, oldestOffered) < 0).sort(compareVersions);
  return older
    .slice(0, -1)
    .filter((version) => `v${version}` !== tag)
    .map(installerKey);
}

/** The package URLs in the catalog's answer for Hatoba. */
export function offeredUrls(manifest) {
  const versions = manifest?.Data?.Versions ?? [];
  return [
    ...new Set(versions.flatMap((version) => (version.Installers ?? []).map((installer) => installer.InstallerUrl))),
  ];
}

async function readCatalog(fetchJson, sleep) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      return offeredUrls(await fetchJson(CATALOG));
    } catch (error) {
      if (attempt === ATTEMPTS) throw new Undecided(`The Store's catalog could not be read: ${error.message}`);
      await sleep(RETRY_MS);
    }
  }
}

async function fetchJson(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.json();
}

/** Prints the keys to delete, one a line. A warning instead says why none can be named. */
export async function main(
  [publicUrl, tag],
  listing,
  { read = fetchJson, sleep = (ms) => new Promise((done) => setTimeout(done, ms)), log = console } = {},
) {
  if (!publicUrl || !tag) throw new Error("Usage: store-bucket.mjs <public URL of the bucket> <tag> < keys.json");
  // The AWS CLI prints null for a bucket without objects.
  const keys = JSON.parse(listing) ?? [];
  try {
    for (const key of staleInstallers(keys, await readCatalog(read, sleep), publicUrl, tag)) log.log(key);
  } catch (error) {
    if (!(error instanceof Undecided)) throw error;
    log.error(`::warning::${error.message}, so no installer is deleted from the bucket.`);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  await main(process.argv.slice(2), Buffer.concat(chunks).toString("utf8"));
}
