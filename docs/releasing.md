# Release Hatoba

A release publishes one commit on `main` as a GitHub Release with the Windows installer, the Linux packages, and the macOS build. The [Release workflow](../.github/workflows/release.yml) builds and signs them, waits for a maintainer to approve, and then tags the commit `vX.Y.Z` and publishes the release, from which installed apps update themselves. The scripts in [`scripts/release`](../scripts/release) prepare the version and run each step of the workflow. Run them from the repository root with Node.js 22 or later.

## Set up the release environment

Do this once. The workflow stops before building until the `release` environment requires a reviewer.

1. In the repository's **Settings → Environments**, create an environment named `release`.
2. Turn on **Required reviewers** and add the maintainers who approve releases.
3. Under **Deployment branches and tags**, choose **Selected branches and tags** and add `main`.

## Set up update signing

Installed apps install an update only when its installer is signed by the update signing key: they check the signature against the public key in `plugins.updater.pubkey` of [`tauri.conf.json`](../apps/desktop/src-tauri/tauri.conf.json), which every build carries. Do this once. The workflow stops before building while the public key is empty, or while the `release-signing` environment is missing or allows deployments from anything but `main`.

1. Generate the key pair outside the repository, and enter a password when asked:

   ```sh
   pnpm tauri signer generate -w <a folder outside the repository>/hatoba-updater.key
   ```

2. Back up `hatoba-updater.key` and its password offline. GitHub never shows a secret again after you save it, so the backup is the only copy.
3. In the repository's **Settings → Environments**, create an environment named `release-signing`. Leave **Required reviewers** off: the build jobs that use it run before the approval in the `release` environment. Under **Deployment branches and tags**, choose **Selected branches and tags** and add `main`.
4. Add two environment secrets to `release-signing`: `TAURI_SIGNING_PRIVATE_KEY` with the contents of `hatoba-updater.key`, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` with its password.
5. Set `plugins.updater.pubkey` in `tauri.conf.json` to the contents of `hatoba-updater.key.pub`, and merge that change to `main`.

### If the signing key is lost or exposed

Installed apps trust only the public key they were built with.

- **Lost key or password.** No later release can update the installed apps. Generate a new key pair, replace the secrets and the public key, and say in the next release note that users must download and run that installer by hand once. Later versions update as before.
- **Exposed key.** Whoever has the key and its password can sign installers that installed apps accept, if they can also get those apps to download them, for example by publishing a release in this repository. Replace the key as for a lost key, so that versions from the next release on reject installers signed with the exposed key.

## Set up Windows code signing

**Build (Windows)** code-signs the installers, their uninstallers, and the programs and plugins in them with a certificate profile in [Azure Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/), using `signtool` and Microsoft's Artifact Signing plugin. The job signs in to Azure with its OpenID Connect token from GitHub, so the repository holds no Azure password or key, and Azure accepts the token only from jobs in the `release-signing` environment, which allows only `main`. Do this once, after [Set up update signing](#set-up-update-signing):

1. In Microsoft Entra ID, register an app without a client secret, and give it the **Artifact Signing Certificate Profile Signer** role on the certificate profile.
2. Add a federated credential to the app with the issuer `https://token.actions.githubusercontent.com`, the audience `api://AzureADTokenExchange`, and the subject `repo:scarletkc@50803289/Hatoba@1409494183:environment:release-signing`. Azure accepts only this exact subject. GitHub writes the owner's and the repository's IDs into it: `gh api repos/scarletkc/Hatoba/actions/oidc/customization/sub` shows the part before `:environment:`.
3. In the `release-signing` environment, add the secrets `AZURE_CLIENT_ID` and `AZURE_TENANT_ID` with the app's client ID and tenant ID. Add the variables `ARTIFACT_SIGNING_ENDPOINT` with the endpoint of the Artifact Signing account's region, such as `https://eus.codesigning.azure.net`, `ARTIFACT_SIGNING_ACCOUNT` with the account's name, and `ARTIFACT_SIGNING_PROFILE` with the certificate profile's name.

The job stops before compiling while any of the five is missing, and fails when an installer it built, or the uninstaller in it, isn't signed. CI builds installers without code signing.

Each signature carries a timestamp, so it stays valid after its certificate expires: Artifact Signing issues certificates that last three days. To sign with another Artifact Signing account, set it up as above and replace the five settings. Installed apps check an update only against the update signing key, so another code signing certificate doesn't affect updates.

## Prepare the version and the release note

The app and the crates share one version. `VERSION_FILES` in [`scripts/release/version.mjs`](../scripts/release/version.mjs) lists the files that record it, and a test in CI fails when they disagree. The sync Worker has a version of its own, which the pull request that changes the Worker raises ([Raise the Worker version](development.md#raise-the-worker-version)), so a release leaves it as it is.

On a `release/vX.Y.Z` branch from the latest `main`, run:

```sh
node scripts/release/bump.mjs minor --note "Release title"
```

The version argument is `patch` (the default), `minor`, `major`, or an explicit version such as `1.2.3` or `v1.3.0-rc.1`. A version is `MAJOR.MINOR.PATCH`, optionally followed by `-alpha.N`, `-beta.N`, or `-rc.N`, and the new version must be greater than the current one. From a prerelease, `patch` moves to its final release. When `skills/hatoba-cli` substantively changed since the previous release, the script also updates `metadata.hatoba-version` in `skills/hatoba-cli/SKILL.md` so the app knows installed copies from earlier releases are out of date; otherwise it leaves the skill untouched. The script also refreshes the snapshot of [models.dev](https://models.dev)'s data that the app uses until it fetches the data itself (`crates/hatoba-ai/src/models/models-dev.json`) with Cargo; when models.dev cannot be reached, it says so and the snapshot stays as it is. Add `--dry-run` to list the files without changing them.

`--note` creates `docs/release-notes/X.Y.Z.md` with a `## Release title` heading. Below the heading, write what users get and what they must do, such as redeploying their Worker. A note is optional when an earlier release exists, except when `skills/hatoba-cli` substantively changed since the previous release: then `metadata.hatoba-version` in `skills/hatoba-cli/SKILL.md` must match the release version and the note must explain what agents now do differently and include `npx skills update hatoba-cli -g`, or `node scripts/release/release.mjs check` fails. Every note file must have both the heading and a body.

To release the version that the files already record, such as the first release, skip `bump.mjs` and create the note by hand. Without an earlier release there is no changelog, so the note is required.

Check the release and preview its notes:

```sh
node scripts/release/release.mjs check
node scripts/release/release.mjs notes --output target/release-notes.md
```

Commit the changes, open a pull request titled `chore(release): prepare vX.Y.Z`, and squash-merge it. Merging it starts the release.

## Publish

1. The [Start release workflow](../.github/workflows/start-release.yml) runs the Release workflow on `main` when a push to `main` raises the version to one without a release tag. To run it yourself, choose `main` in **Actions → Release → Run workflow**. The workflow releases the release pull request's commit, where `main` got the version it records, or a later commit that changed that version's release note, such as a fix to it (`releaseCommit` in [`scripts/release/target.mjs`](../scripts/release/target.mjs)). It does not release the latest commit: what is merged after them goes into the next release. The installers are built from that commit, and the release tags it.
2. **Preflight** runs the script tests and checks that:
   - the version files agree, and `vX.Y.Z` does not point to another commit
   - the release note is valid, or no note is required (an earlier release exists and `skills/hatoba-cli` did not substantively change since it); when `skills/hatoba-cli` substantively changed since the previous release, `metadata.hatoba-version` in `skills/hatoba-cli/SKILL.md` must match the release version and the note is required and must include `npx skills update hatoba-cli -g`
   - `plugins.updater.pubkey` in `tauri.conf.json` is a public key
   - CI passed on the commit, or on an earlier commit that differs from it only in files CI skips (Markdown files and `docs/`) and in the release version. CI on the commit before the release pull request on `main` therefore covers it, unless `bump.mjs` also refreshed the models.dev snapshot. While such a run is still going, Preflight waits up to 40 minutes for it. A run on `main` passes without repeating the tests that the commit's pull request passed on the same files
   - the `release` environment requires a reviewer, and the `release-signing` environment allows deployments only from `main`

   It then writes the release notes to the run summary.
3. Three jobs build the installers, sign the ones that installed apps update from with the update signing key, and check each signature against the public key in `tauri.conf.json`. Each job uploads its installers and their `.sig` signatures as an artifact. `INSTALLERS` in [`scripts/release/installers.mjs`](../scripts/release/installers.mjs) names the files.
   - **Build (Windows)** code-signs the installers and the programs in them, as [Set up Windows code signing](#set-up-windows-code-signing) describes, and uploads `Hatoba_X.Y.Z_windows-x64-setup.exe` and the [Microsoft Store](#microsoft-store) installer `Hatoba_X.Y.Z_windows-x64-store-setup.exe` as the `hatoba-windows` artifact.
   - **Build (Linux)** builds on Ubuntu 22.04, so that the packages run on systems with glibc 2.35 or later, and uploads `Hatoba_X.Y.Z_linux-x64.deb` and `Hatoba_X.Y.Z_linux-x64.AppImage` as the `hatoba-linux` artifact.
   - **Build (macOS)** builds for Apple Silicon and uploads `Hatoba_X.Y.Z_macos-apple-silicon.dmg`, which people download, and `Hatoba_X.Y.Z_macos-apple-silicon-update.app.tar.gz`, which installed apps update from, as the `hatoba-macos` artifact. The app is ad-hoc signed and not notarized.
4. **Publish** waits for approval. Read the notes in the run summary, and run the manual checks in [§12 Testing](hatoba-spec.md#12-testing) with the installers from the artifacts. When someone with a Mac can, have them download the `hatoba-macos` artifact and open the DMG before you approve. Approve the deployment to publish, or reject it to stop without publishing.

Publishing writes `SHA256SUMS.txt` with the checksum of each installer and `latest.json`, which tells installed apps the version, the release notes, and where to download the installer for their platform and package type. It then tags the commit `vX.Y.Z` and creates the release **Hatoba vX.Y.Z** with the installers, their signatures, and those two files. A prerelease is marked as a pre-release and never becomes the latest release. Installed apps find the release as soon as it is published, as [Distribution in §11](hatoba-spec.md#11-non-functional-requirements) describes.

Last, the **Site** job runs the [Site workflow](../.github/workflows/site.yml), which rebuilds the website: its download page offers the newest stable release, or the newest prerelease while there is no stable one, and its docs and the demo on its home page become the built-in skill and the frontend as of that release. The workflow opens the demo before it deploys and stops if the demo doesn't reach its first approval card. `INSTALL_STEPS` in [`scripts/release/notes.mjs`](../scripts/release/notes.mjs) holds the install steps that both the release notes and the download page give; the website's translations of them are in [`apps/site/src/i18n/install.ts`](../apps/site/src/i18n/install.ts), whose test fails until they follow a change to the English.

For a stable release, the **winget**, **AUR**, and **npm** jobs then update Hatoba's packages, as [Package managers](#package-managers) describes, and the **Microsoft Store** job gives the Store the release, as [Microsoft Store](#microsoft-store) describes.

## Release notes

`composeNotes` in [`scripts/release/notes.mjs`](../scripts/release/notes.mjs) builds the release notes from:

1. The note in `docs/release-notes/X.Y.Z.md`, when there is one.
2. Install instructions for each installer.
3. A changelog of the commits since the previous release, with a link to the full diff. Breaking changes, features, fixes, and performance improvements each have a section, sorted by the commits' Conventional Commits headers. The other commits are folded under **Other changes**.

`latest.json` carries the same notes without the install instructions and with each pull request number at the end of a line as a link, and **Settings → About** shows them with the update.

The previous release is the highest `vX.Y.Z` tag that the release commit contains and that is lower than the new version. A stable release skips prereleases, so its changelog covers the whole prerelease cycle, while a prerelease compares with any earlier release. For example, `1.3.0` compares with `v1.2.0` even when `v1.3.0-rc.1` exists, and `1.3.0-rc.2` compares with `v1.3.0-rc.1`.

## Package managers

Each stable release reaches winget, Scoop, the AUR, and npm once it is published. Prereleases are not submitted.

- **winget.** The **winget** job runs [Komac](https://github.com/russellbanks/Komac), which takes the manifests of the newest `ScarletKc.Hatoba` version in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs), points them at the release's Windows installer, and opens a pull request there from your fork. A winget moderator merges it. The job runs only the Komac release that `KOMAC_VERSION` names, and stops when its download doesn't match `KOMAC_SHA256`. To move to a newer Komac, for example when winget-pkgs asks for a newer manifest version, set `KOMAC_VERSION` to that release and `KOMAC_SHA256` to the checksum of its `x86_64-unknown-linux-gnu.tar.gz` in the release's `SHA256SUMS`.
- **Scoop.** The `hatoba` manifest in the [Extras bucket](https://github.com/ScoopInstaller/Extras) has `checkver` and `autoupdate`: the bucket's Excavator workflow checks the latest stable release every four hours and updates the manifest's version and hash from `SHA256SUMS.txt`. Nothing runs in this repository.
- **AUR.** While the repository variable `AUR_PUBLISH` is `true`, the **AUR** job sets `pkgver` in [`packaging/aur/PKGBUILD`](../packaging/aur/PKGBUILD) to the release's version, fills in the checksums from the release, builds the package to check it, and pushes it with its `.SRCINFO` to [`hatoba-bin`](https://aur.archlinux.org/packages/hatoba-bin).
- **npm.** While the repository variable `NPM_PUBLISH` is `true`, the **npm** job writes the coding agents' plugin in [`packaging/agent-plugin`](../packaging/agent-plugin) with the skill and the release's version, using [`scripts/release/agent-plugin.mjs`](../scripts/release/agent-plugin.mjs), and publishes it to npm as [`hatoba-agent-plugin`](https://www.npmjs.com/package/hatoba-agent-plugin), with provenance, unless npm already has that version, for example because it was published by hand. It publishes through trusted publishing, where npm accepts the job's GitHub identity in place of a token, so it runs on Node.js 24, whose npm supports it.

winget, Scoop, and the AUR find the files by their names in the release (`INSTALLERS` in [`scripts/release/installers.mjs`](../scripts/release/installers.mjs)). Renaming the Windows installer also needs a change to the installer URL in the winget job and to the `autoupdate` URL of the Scoop manifest. Renaming the deb package needs a change to the URL in `source` of the PKGBUILD.

### Set up the package managers

Do this once. Until `AUR_PUBLISH` and `NPM_PUBLISH` are set, the AUR and npm jobs are skipped.

1. In the repository's **Settings → Environments**, create an environment named `packages`. Leave **Required reviewers** off. Under **Deployment branches and tags**, choose **Selected branches and tags** and add `main`.
2. For winget:
   1. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) to your account.
   2. Create a classic personal access token with the `public_repo` and `workflow` scopes, and add it to the `packages` environment as the secret `WINGET_TOKEN`. Komac can't open pull requests in winget-pkgs with a fine-grained token, and it needs `workflow` to sync the fork. The token can write to every public repository of its account: to keep it away from yours, fork and create the token on a separate account. Komac opens the pull requests from the fork of the token's account.
   3. Submit the first version by hand, because the winget job builds each version from the manifests of the one before. Install [Komac](https://github.com/russellbanks/Komac), save the token with `komac token add`, and run:

      ```sh
      komac new ScarletKc.Hatoba --version X.Y.Z --urls https://github.com/scarletkc/Hatoba/releases/download/vX.Y.Z/Hatoba_X.Y.Z_windows-x64-setup.exe --publisher ScarletKc --package-name Hatoba --moniker hatoba --license MIT --submit
      ```

      Komac reads the rest from the installer and asks for the fields it cannot read. Check that the installer manifest says `Architecture: x64`: Komac reads the architecture of the 32-bit NSIS stub, `x86`. On the pull request, agree to Microsoft's CLA when its bot asks.
3. For the AUR:
   1. If someone else maintains `hatoba-bin`, ask them to add your AUR account as a co-maintainer.
   2. Generate an SSH key without a passphrase with `ssh-keygen -t ed25519 -N '' -C hatoba-bin -f <a folder outside the repository>/aur`. Add `aur.pub` under **My Account → SSH Public Key** on the AUR, and add the contents of `aur` to the `packages` environment as the secret `AUR_SSH_PRIVATE_KEY`. The key can push to every package of your AUR account.
   3. Once the account can push to `hatoba-bin`, add the repository variable `AUR_PUBLISH` with the value `true` under **Settings → Secrets and variables → Actions → Variables**.
4. For Scoop, open a package request issue in [ScoopInstaller/Extras](https://github.com/ScoopInstaller/Extras/issues/new/choose), then a pull request that adds `bucket/hatoba.json` and closes the issue.
5. For npm:
   1. Publish the first version by hand, because npm sets up trusted publishing only for a package it already has. With an npm account that has two-factor authentication on, run:

      ```sh
      node scripts/release/agent-plugin.mjs target/hatoba-agent-plugin
      cd target/hatoba-agent-plugin
      npm login
      npm publish
      ```

   2. On npmjs.com, in the package's **Settings**, under **Publishing access**, choose **Require two-factor authentication and disallow bypass 2fa tokens**, so that only trusted publishers and maintainers who pass two-factor authentication can publish.
   3. Add the repository variable `NPM_PUBLISH` with the value `true`, as for `AUR_PUBLISH`.
   4. At most two days before you approve the first release that publishes the package, add a trusted publisher in the package's **Settings**: choose **GitHub Actions**, and enter `scarletkc`, `Hatoba`, the workflow `release.yml`, and the environment `packages`. Under **Allowed actions**, allow `npm publish`: a new trusted publisher allows only `npm stage publish`, and the npm job runs `npm publish`. npm expires a trusted publisher that hasn't published within two days of being added, and the version published by hand doesn't count; the npm job publishes right after **Publish** is approved, and from then on the trusted publisher doesn't expire. A trusted publisher can't be edited once added; to correct one, or to replace one that expired, delete it and add it again.

### When a submission fails

- **winget, before its pull request.** When the job stops before it opens a pull request, for example because `WINGET_TOKEN` expired or the fork could not be synced, fix the cause and choose **Re-run failed jobs**. A rerun uses the release commit, so it cannot pick up a new Komac: when the pinned Komac is the cause, for example because its download no longer matches the checksum or winget-pkgs needs a newer version, update the pin on `main` for the next release, and submit this one by running the job's two `komac` commands by hand.
- **winget, after its pull request.** Once the pull request exists, don't rerun the job: follow the bot's comments on the pull request, and push fixes to its branch in your fork. When an antivirus engine flags the installer, submit it to [Microsoft's file submission](https://www.microsoft.com/wdsi/filesubmission) as a false positive, then ask on the pull request for validation to run again.
- **AUR.** A rerun uses the release commit, so it cannot pick up a fix to the PKGBUILD. When the test build fails, for example because the package needs a new dependency, fix `packaging/aur/PKGBUILD` on `main`, then push the fixed version by hand: clone `ssh://aur@aur.archlinux.org/hatoba-bin.git`, copy the PKGBUILD in, set `pkgver` (and raise `pkgrel` when the AUR already has that version), run `updpkgsums` and `makepkg --printsrcinfo > .SRCINFO`, and commit and push both files. When the push was refused, check the SSH key and the co-maintainer access, then rerun the job.
- **Scoop.** When the manifest stops updating, fix it with a pull request to the Extras bucket.
- **npm.** When the job fails, for example because the trusted publisher on npmjs.com names another workflow or environment, doesn't allow `npm publish`, or expired before its first publish, delete the trusted publisher, add it again as in [Set up the package managers](#set-up-the-package-managers), and choose **Re-run failed jobs**.

## Microsoft Store

In Partner Center, Hatoba is an EXE app, Store ID `XPDP4VZV2PQK0L`, whose package is the release's `Hatoba_X.Y.Z_windows-x64-store-setup.exe`. **Build (Windows)** bundles it with [`tauri.microsoftstore.conf.json`](../apps/desktop/src-tauri/tauri.microsoftstore.conf.json), so it differs from the other installer in three ways:

- It carries the WebView2 Runtime, because a Store installer may not download anything while it runs.
- It has no updater signature. Copies installed from the Store update themselves from the other installer, as winget's do.
- Run silently, it leaves an installed Hatoba of the same or a newer version as it is and exits with 0. The Store offers Install even where Hatoba was installed another way or has updated itself past the Store's version, and would otherwise put the older version back.

Partner Center refuses a package URL that redirects, as the downloads of a GitHub release do, so the Store's package URL is a copy of the installer in the R2 bucket `hatoba-downloads`.

While the repository variable `MSSTORE_PUBLISH` is `true`, the **Microsoft Store** job of a stable release runs the [Microsoft Store workflow](../.github/workflows/microsoft-store.yml) in its `submit` mode:

1. It copies the release's Store installer to the bucket and checks that `https://dl.hatoba.fog.moe/vX.Y.Z/Hatoba_X.Y.Z_windows-x64-store-setup.exe` serves it.
2. [`submit.py`](../packaging/microsoft-store/submit.py) compares the product's draft submission in [Partner Center](https://partner.microsoft.com/dashboard/apps-and-games/overview) with that URL and with the text and images in [`packaging/microsoft-store`](../packaging/microsoft-store/README.md), writes what differs to the draft, and reads the draft back.
3. It submits the draft for certification, which can take three business days. The run summary lists what changed.
4. It deletes from the bucket the installers that the Store has moved past.

The workflow decides the package URL and, in each language, the listing's text and images. The rest of the submission stays as Partner Center has it and is edited there: the properties, with the support contact and the notes for certification, the availability, the installer parameters, and which languages the listing has.

In the package's details in Partner Center, leave the last table empty, the one for return codes of other installation failures. A package that the workflow writes loses a return code entered there, and the run then stops because the draft doesn't read back as written. The URL for all other return codes covers them.

The Store takes no change while a submission is in certification. A run in that time leaves the draft as it is and says so in its summary, so the Store misses that release: the next release brings it up to date, or a run by hand once the certification is over.

To run the workflow by hand, choose `main` in **Actions → Microsoft Store → Run workflow**, enter a release's tag, and choose a mode:

- `check` lists what differs between the draft and the release and which installers a run would delete, and changes nothing.
- `draft` also copies the installer and writes the differences to the draft, where Partner Center shows them.
- `submit` also submits the draft, whether or not this run changed it.

The job of a release takes the listing from the release commit. A run by hand takes it from `main`, so it also brings a change to the listing's text or images to the Store between releases: run it with the tag of the release that the Store offers.

When the job of a release fails, fix the cause on `main` and run the workflow by hand in `submit` mode with the release's tag, because a rerun of the job uses the release commit and cannot pick up the fix. A run writes only what still differs, commits a package again when Partner Center refused the last one, and submits a draft that an earlier run wrote and could not submit. It stops before it submits when the draft doesn't read back as written. After that stop, correct in Partner Center what the message names before the next run, which submits the draft as it finds it.

The Store installs Hatoba from the file at its package URL, so that file must not change, and a version must stay in the bucket while the Store offers it. Each version takes about 300 MB. A run asks the Store's public catalog which package it offers and deletes the Store installers of older versions, except the newest of them. That one is usually the package the Store offered before, which a Store client that read the catalog a moment earlier may still download. After a release that the Store skipped or refused, it is that release's installer instead. When the catalog can't be read, or names a package that is not in the bucket, the run deletes nothing and warns.

### Set up the Microsoft Store

Do this once, with a Partner Center account whose publisher display name is `ScarletKc`, the `bundle.publisher` in [`tauri.conf.json`](../apps/desktop/src-tauri/tauri.conf.json). [Tauri's Store guide](https://v2.tauri.app/distribute/microsoft-store/) warns that the Store refuses a publisher that matches the product name.

1. Under **Apps and games**, choose **New product**, then **EXE or MSI app**, and reserve the name Hatoba. A name that gets no submission within three months is released.
2. In the Cloudflare account that holds `fog.moe`, create an R2 bucket named `hatoba-downloads`. In the bucket's **Settings**, under **Custom Domains**, connect `dl.hatoba.fog.moe`, and leave the public development URL off. Under **R2 → Manage API tokens**, create an account API token with **Object Read & Write** for that bucket only. In the `packages` environment of [Set up the package managers](#set-up-the-package-managers), add the token's access key ID, secret access key, and S3 endpoint (`https://<account ID>.r2.cloudflarestorage.com`) as the secrets `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, and `R2_ENDPOINT`, and `https://dl.hatoba.fog.moe` as the variable `R2_PUBLIC_URL`.
3. Make the first submission by hand, because the submission API updates only a product that has one. Copy the latest stable release's Store installer to the bucket as `vX.Y.Z/Hatoba_X.Y.Z_windows-x64-store-setup.exe`. Under **Packages**, enter its URL at `https://dl.hatoba.fog.moe`, the architecture x64, the app type EXE, the installer parameters `/S`, and the app's languages.
4. Under **Properties**, give the privacy policy, [`PRIVACY.md`](../PRIVACY.md) on GitHub. Say in the submission that Hatoba shows replies from generative AI, as Store policy 11.16 requires.
5. Fill in the Store listings of the four languages from [`packaging/microsoft-store`](../packaging/microsoft-store/README.md): their text, the box art and poster art, and the screenshots. Their descriptions already say what policy 11.16 asks. The workflow writes them from the next submission on.
6. Give the workflow the submission API. Microsoft's [submission API page](https://learn.microsoft.com/en-us/windows/apps/publish/store-submission-api) describes, under its prerequisites, how to associate a Microsoft Entra application with the Partner Center account, with the **Manager** role, and how to create a client secret for it. To the `packages` environment, add that application's tenant ID, client ID, and client secret as the secrets `MSSTORE_TENANT_ID`, `MSSTORE_CLIENT_ID`, and `MSSTORE_CLIENT_SECRET`. Add the seller ID from **Account settings → Legal info** as `MSSTORE_SELLER_ID`, and the Partner Center ID from the product's **Product identity** page, which is not the Store ID, as `MSSTORE_PRODUCT_ID`. A client secret lasts two years at most: create a new one before it expires, and replace `MSSTORE_CLIENT_SECRET`.
7. Run the Microsoft Store workflow by hand in `check` mode. Once it lists the differences, add the repository variable `MSSTORE_PUBLISH` with the value `true`, as for `AUR_PUBLISH`.

## Retry a failed release

On the page of the failed run, choose **Re-run failed jobs**. The rerun uses the same commit and keeps the artifacts of the jobs that passed, and the **Publish** job waits for approval again. Published releases are immutable, so their files and tag can't change: a release that already has every file is left as it is, and one that is missing a file can't get it, so prepare the next version instead. It stops before publishing when:

- `vX.Y.Z` already points to another commit. Bump to a new version instead of moving the tag.
- A draft release uses the tag. Review the draft on GitHub, delete or publish it, and rerun the job.
- The release's pre-release mark does not match the version. Correct it on GitHub and rerun the job.
- GitHub refuses the job's token: `gh release create` answers `HTTP 403: Resource not accessible by integration`. It did so for v0.9.0 although the token had `contents: write`, and again after the tag was pushed by hand. Why is not known. Publish the release from your computer instead, with a `gh` login that has the `repo` and `workflow` scopes. Run the script in a checkout of the release commit, because it releases the commit it runs on, and give it the files that the run built:

  ```sh
  git fetch origin
  git worktree add --detach ../hatoba-release <release commit>
  cd ../hatoba-release
  gh run download <run ID> --name release-notes --dir release-notes
  gh run download <run ID> --name hatoba-windows --dir dist
  gh run download <run ID> --name hatoba-linux --dir dist
  gh run download <run ID> --name hatoba-macos --dir dist
  GH_TOKEN="$(gh auth token)" node scripts/release/release.mjs publish --notes release-notes/release-notes.md --dist dist
  ```

  The job's error names the release commit, and the run ID is the number after `/runs/` in the address of the run's page. Then choose **Re-run failed jobs**: **Publish** leaves the finished release as it is, and the jobs after it run.

When the release commit itself needs a fix, for example because a build fails on it, merge the fix and prepare the next version: the workflow releases only the commit that set the version.
