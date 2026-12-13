import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { ROOT, git, gitRaw } from "../lib/git.mjs";
import { CHECKSUMS, LATEST, installerNames } from "./installers.mjs";
import { releaseTarget } from "./target.mjs";
import { NOTES_DIR, VERSION, compareVersions, isPrerelease, parseVersion } from "./version.mjs";

const SKILL_DIR = "skills/hatoba-cli";
export const SKILL_FILE = `${SKILL_DIR}/SKILL.md`;
const SKILL_UPDATE_COMMAND = "npx skills update hatoba-cli -g";

export function handwrittenNote(version, root = ROOT) {
  const path = `${NOTES_DIR}/${version}.md`;
  if (!existsSync(join(root, path))) return null;
  const text = readFileSync(join(root, path), "utf8").trim();
  const [heading, ...body] = text.split("\n");
  if (!/^## \S/.test(heading)) throw new Error(`${path} must start with a '## <title>' heading.`);
  if (!body.join("\n").trim())
    throw new Error(`${path} has a heading but no body. Write the release note below the heading.`);
  return text;
}

/** A stable release skips prereleases, so its changelog covers the whole prerelease cycle. */
export function previousRelease(version, root = ROOT) {
  const stable = !isPrerelease(version);
  const earlier = git(["tag", "--merged", "HEAD"], root)
    .split("\n")
    .filter((tag) => tag.startsWith("v") && VERSION.test(tag.slice(1)))
    .map((tag) => tag.slice(1))
    .filter((v) => compareVersions(v, version) < 0 && !(stable && isPrerelease(v)));
  const previous = earlier.sort(compareVersions).at(-1);
  return previous === undefined ? null : `v${previous}`;
}

export function commitsSince(tag, root = ROOT) {
  return git(["log", "--reverse", "--format=%h%x1f%s%x1f%b%x1e", `${tag}..HEAD`], root)
    .split("\x1e")
    .map((record) => record.trim())
    .filter(Boolean)
    .map((record) => {
      const [hash, subject, body = ""] = record.split("\x1f");
      return { hash, subject, body };
    });
}

const HEADER = /^(?<type>[A-Za-z]+)(?:\((?<scope>[^()]*)\))?(?<bang>!)?: (?<description>.+)$/;
const BREAKING_FOOTER = /^BREAKING[ -]CHANGE: /m;
const PULL_REQUEST = /\(#\d+\)$/;
const SECTIONS = [
  ["breaking", "Breaking changes"],
  ["feat", "Features"],
  ["fix", "Fixes"],
  ["perf", "Performance"],
];

export function groupCommits(commits) {
  const groups = Object.fromEntries([...SECTIONS.map(([key]) => [key, []]), ["other", []]]);
  for (const { hash, subject, body } of commits) {
    const header = HEADER.exec(subject)?.groups;
    let group = "other";
    if (header && (header.bang || BREAKING_FOOTER.test(body))) group = "breaking";
    else if (header && ["feat", "fix", "perf"].includes(header.type)) group = header.type;
    const text = group === "other" ? subject : `${header.scope ? `**${header.scope}:** ` : ""}${header.description}`;
    // Squash-merged pull requests end with (#N), which GitHub links; other commits get their hash.
    groups[group].push(`- ${text}${PULL_REQUEST.test(subject) ? "" : ` (${hash})`}`);
  }
  return groups;
}

function changelog(previous, tag, repository, root) {
  const groups = groupCommits(commitsSince(previous, root));
  const parts = ["## Changelog", `Changes since ${previous}:`];
  for (const [key, title] of SECTIONS) {
    if (groups[key].length > 0) parts.push(`### ${title}`, groups[key].join("\n"));
  }
  if (groups.other.length > 0) {
    parts.push("<details>\n<summary>Other changes</summary>", groups.other.join("\n"), "</details>");
  }
  parts.push(`[Full diff](https://github.com/${repository}/compare/${previous}...${tag})`);
  return parts.join("\n\n");
}

/**
 * The website translates the steps in apps/site/src/i18n/install.ts, whose test fails when the
 * English here changes.
 */
export const INSTALL_STEPS = {
  windows: {
    heading: "Windows",
    bundles: ["nsis"],
    steps: ({ nsis }) =>
      `download \`${nsis}\` and run it. It installs Hatoba for the current user and needs no administrator rights. The installer is not code-signed, so Windows SmartScreen may stop it: choose **More info**, then **Run anyway**.`,
  },
  linux: {
    heading: "Linux (x86_64)",
    bundles: ["deb", "appimage"],
    steps: ({ deb, appimage }) =>
      `on Debian, Ubuntu, and distributions based on them, download \`${deb}\` and install it with \`sudo apt install ./${deb}\`. On other distributions, download \`${appimage}\`, make it executable with \`chmod +x ${appimage}\`, and run it.`,
  },
  macos: {
    heading: "macOS (Apple Silicon, experimental)",
    bundles: ["dmg"],
    steps: ({ dmg }) =>
      `on macOS 13 or later, download \`${dmg}\`, open it, and drag Hatoba to Applications. The app is not signed with an Apple Developer ID or notarized, so macOS blocks it the first time you open it: close the warning, go to **System Settings → Privacy & Security**, choose **Open Anyway** under **Security**, and enter your login password. After an update, macOS may ask whether Hatoba can use its keychain items: enter your login password and choose **Always Allow**, because sync fails if you deny it.`,
  },
};

function installSection(version) {
  const names = installerNames(version);
  return [
    "## Install",
    ...Object.values(INSTALL_STEPS).map(({ heading, steps }) => `**${heading}:** ${steps(names)}`),
    `\`${CHECKSUMS}\` has the SHA-256 checksum of each file. The \`.sig\` files, \`${names.app}\`, and \`${LATEST}\` are for the app's updater, so you don't need to download them.`,
  ].join("\n\n");
}

function splitFrontmatter(text) {
  const normalized = text.replaceAll("\r\n", "\n");
  if (!normalized.startsWith("---\n")) return null;
  const lines = normalized.split("\n");
  const end = lines.findIndex((line, i) => i > 0 && (line === "---" || line === "..."));
  if (end === -1) return null;
  return { lines: lines.slice(1, end), rest: lines.slice(end).join("\n") };
}

const HATOBA_VERSION_LINE = /^(\s+hatoba-version:\s*)(?:"([^"]*)"|'([^']*)'|(\S+))\s*$/;

export function readSkillVersion(text) {
  const fm = splitFrontmatter(text);
  if (fm === null) return null;
  let inMetadata = false;
  for (const line of fm.lines) {
    if (/^metadata:\s*$/.test(line)) {
      inMetadata = true;
      continue;
    }
    const inline = /^metadata:\s*\{[^}]*hatoba-version:\s*(?:"([^"]*)"|'([^']*)'|([^\s,}]+))/.exec(line);
    if (inline) return inline[1] ?? inline[2] ?? inline[3] ?? null;
    if (inMetadata) {
      if (/^\S/.test(line)) {
        inMetadata = false;
        continue;
      }
      const match = HATOBA_VERSION_LINE.exec(line);
      if (match) return match[2] ?? match[3] ?? match[4] ?? null;
    }
  }
  return null;
}

export function setSkillVersion(text, version) {
  parseVersion(version);
  const fm = splitFrontmatter(text);
  if (fm === null) throw new Error(`${SKILL_FILE} has no YAML frontmatter.`);
  const lines = [...fm.lines];
  let metadataIndex = -1;
  let versionIndex = -1;
  for (let i = 0; i < lines.length; i += 1) {
    if (/^metadata:\s*$/.test(lines[i])) {
      metadataIndex = i;
      for (let j = i + 1; j < lines.length && !/^\S/.test(lines[j]); j += 1) {
        if (HATOBA_VERSION_LINE.test(lines[j])) {
          versionIndex = j;
          break;
        }
      }
      break;
    }
  }
  if (versionIndex !== -1) {
    lines[versionIndex] = lines[versionIndex].replace(HATOBA_VERSION_LINE, `$1"${version}"`);
  } else if (metadataIndex !== -1) {
    lines.splice(metadataIndex + 1, 0, `  hatoba-version: "${version}"`);
  } else {
    lines.push("metadata:", `  hatoba-version: "${version}"`);
  }
  return `---\n${lines.join("\n")}\n${fm.rest}`;
}

export function stripSkillVersion(text) {
  const fm = splitFrontmatter(text);
  if (fm === null) return text.replaceAll("\r\n", "\n");
  const lines = [...fm.lines];
  for (let i = 0; i < lines.length; i += 1) {
    if (!/^metadata:\s*$/.test(lines[i])) continue;
    let end = i + 1;
    while (end < lines.length && !/^\S/.test(lines[end])) end += 1;
    const kept = lines.slice(i + 1, end).filter((line) => !HATOBA_VERSION_LINE.test(line));
    if (kept.every((line) => line.trim() === "")) {
      lines.splice(i, end - i);
    } else {
      lines.splice(i + 1, end - i - 1, ...kept);
    }
    break;
  }
  return `---\n${lines.join("\n")}\n${fm.rest}`;
}

export function skillChangedSince(tag, root = ROOT) {
  const paths = git(["diff", "--name-only", `${tag}..HEAD`, "--", SKILL_DIR], root)
    .split("\n")
    .filter(Boolean);
  for (const path of paths) {
    if (path !== SKILL_FILE) return true;
    try {
      const before = gitRaw(["show", `${tag}:${SKILL_FILE}`], root, { stderr: "ignore" });
      const after = gitRaw(["show", `HEAD:${SKILL_FILE}`], root, { stderr: "ignore" });
      if (stripSkillVersion(before) !== stripSkillVersion(after)) return true;
    } catch {
      return true;
    }
  }
  return false;
}

export function composeNotes(version, repository, root = ROOT) {
  const { tag } = releaseTarget(version, root);
  const note = handwrittenNote(version, root);
  const previous = previousRelease(version, root);
  if (previous === null && note === null) {
    throw new Error(
      `${NOTES_DIR}/${version}.md is missing. With no earlier release to list changes from, the release notes come only from that file; create it with a '## <title>' heading and a body.`,
    );
  }
  if (previous !== null && skillChangedSince(previous, root)) {
    const skillVersion = existsSync(join(root, SKILL_FILE))
      ? readSkillVersion(readFileSync(join(root, SKILL_FILE), "utf8"))
      : null;
    if (skillVersion !== version) {
      throw new Error(
        `${SKILL_DIR} changed since ${previous}, so ${SKILL_FILE} must set metadata.hatoba-version to "${version}" (found ${skillVersion ?? "none"}). Run \`node scripts/release/bump.mjs\` or update it.`,
      );
    }
    if (note === null || !note.includes(SKILL_UPDATE_COMMAND)) {
      throw new Error(
        `${SKILL_DIR} changed since ${previous}. Explain what agents now do differently in ${NOTES_DIR}/${version}.md and include \`${SKILL_UPDATE_COMMAND}\`.`,
      );
    }
  }
  const parts = [...(note ? [note] : []), installSection(version)];
  if (previous !== null) parts.push(changelog(previous, tag, repository, root));
  return `${parts.join("\n\n")}\n`;
}

/**
 * The release notes for the updater: without the install instructions, which describe the manual
 * download, and with each trailing (#N) as a link, which GitHub adds only on the release page.
 */
export function updateNotes(notes, version, repository) {
  const install = installSection(version);
  const at = notes.indexOf(install);
  if (at === -1)
    throw new Error(`The release notes have no install section for ${version}. Write them with the notes command.`);
  return [notes.slice(0, at).trimEnd(), notes.slice(at + install.length).trim()]
    .filter(Boolean)
    .join("\n\n")
    .replace(/\(#(\d+)\)$/gm, `([#$1](https://github.com/${repository}/pull/$1))`);
}
