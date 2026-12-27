/**
 * The English text of the site, which zh.ts, zhTW.ts and ja.ts translate. `meta.description` is the one-line
 * description of Hatoba that the README, package.json, and the repository share; the other languages
 * translate it, and every page's description and the structured data start from it.
 */
export const en = {
  meta: {
    description:
      "Open-source desktop SSH client with an AI assistant and end-to-end encrypted sync through your own Cloudflare account or server",
    tagline: "Open-source SSH client with AI and encrypted sync",
    downloadTitle: "Download Hatoba",
    downloadLead: (version: string) => `Download Hatoba ${version} for Windows, Linux, and macOS.`,
  },
  nav: {
    home: "Hatoba home",
    features: "Features",
    download: "Download",
    docs: "Docs",
    github: "GitHub",
    language: "Language",
    skip: "Skip to content",
  },
  platforms: { windows: "Windows", linux: "Linux", macos: "macOS" },
  hero: {
    downloadFor: (platform: string) => `Download for ${platform}`,
    allDownloads: "All downloads",
    github: "View on GitHub",
    available: (version: string) => `Version ${version} for Windows, Linux, and macOS`,
    alt: "Hatoba with the AI assistant beside a terminal, after it found and fixed an nginx 502 error",
  },
  demo: {
    try: "Try it in your browser",
    title: "Hatoba demo",
    note: "A demo with sample data: nothing connects anywhere, and the assistant’s replies are scripted.",
    restart: "Start over",
    newTab: "Open in a new tab",
    close: "Close the demo",
  },
  ai: {
    title: "An AI assistant beside every terminal",
    body: "Describe the problem in the panel next to your terminal. The assistant reads the screen, runs commands, and reads and edits files on the host to find the cause and fix it.",
    points: [
      "Each command waits for your approval, and you can edit it before it runs. In Auto mode, a model you choose approves the safe ones.",
      "Every file it changes shows a diff that you can revert.",
      "Type / for commands and skills, and @ to attach files from the host. Add your own skills and MCP servers.",
      "Use any model with an OpenAI-compatible or Anthropic API, including local ones.",
    ],
    alt: "The approval card for a command the assistant wants to run",
  },
  sync: {
    title: "Sync through your own Cloudflare account or server",
    body: "Hatoba deploys a Worker and a D1 database to your Cloudflare account, then keeps your hosts, keys, and AI conversations in sync between your devices. The free plan usually covers personal use. Or run the same sync server on your own machine with Docker.",
    points: [
      "End-to-end encrypted: data is encrypted on your device before it leaves, so the sync server and its database hold only ciphertext.",
      "No Hatoba server: sync runs entirely in your own Cloudflare account or on your own server.",
      "Optional: everything works offline without it.",
    ],
    alt: "The sync Worker deployed to a Cloudflare account, with every step checked off",
  },
  essentials: {
    title: "Everything you need from an SSH client",
    items: [
      {
        term: "Hosts",
        text: "Groups, tags, favorites, and fuzzy search. Import ~/.ssh/config, connect through ProxyJump or a SOCKS5 or HTTP proxy, or type ssh user@host to connect without saving a host.",
      },
      {
        term: "Resource usage",
        text: "The status, CPU, memory, disks, and network of every saved host, right on the hosts page, read over SSH with nothing to install on the servers.",
      },
      {
        term: "Terminal",
        text: "A session list in the sidebar, truecolor, CJK input methods, search, clickable links, and a confirmation before a multi-line paste.",
      },
      {
        term: "SFTP",
        text: "A file panel beside the terminal, with drag-and-drop upload, downloads that you can cancel, and remote files edited in your own editor and uploaded on every save.",
      },
      {
        term: "Port forwarding",
        text: "Local, remote and SOCKS forwards that can start with the connection or run without a terminal.",
      },
      {
        term: "Keys",
        text: "Passwords, Ed25519, ECDSA, and RSA keys, ssh-agent, and keyboard-interactive 2FA. Import OpenSSH, PEM, and PuTTY keys, or generate new ones.",
      },
    ],
    alt: "The hosts page as cards, with the CPU, memory, and disk usage of every host",
  },
  security: {
    title: "Encrypted on your device",
    body: "A master password unlocks your vault. Keys are derived from it with Argon2id, and every item is encrypted with AES-256-GCM before it is stored or synced. If you forget the master password and lose the recovery code, your data cannot be recovered.",
    openSource: "Hatoba is open source under the MIT license, so you can check how it handles your data.",
    link: "Read the security model",
  },
  cta: {
    title: "Get Hatoba",
    body: "Free and open source, for Windows 10 and 11, Linux on x86_64, and Apple Silicon Macs.",
  },
  footer: {
    releases: "Releases",
    report: "Report a problem",
    security: "Security policy",
    privacy: "Privacy policy",
    contributing: "Contributing",
    sponsor: "Sponsor",
    license: "Hatoba is released under the MIT license.",
  },
  download: {
    official:
      "Hatoba is free and open source. The only official downloads are the ones listed here and on GitHub Releases.",
    released: (version: string, date: string) => `Version ${version}, released ${date}.`,
    notes: "Release notes",
    preview: (version: string) => `A preview of version ${version} is out.`,
    previewLink: "See the preview",
    thisDevice: "For this device",
    requirements: {
      windows: "Windows 10 or 11 (x64).",
      linux:
        "x86_64. Sync keeps its credentials in the Secret Service, so it needs GNOME Keyring, KWallet, or another Secret Service provider.",
      macos: "Apple Silicon, macOS 13 or later.",
    },
    files: {
      nsis: "Installer (.exe)",
      deb: "Debian and Ubuntu (.deb)",
      appimage: "Other distributions (AppImage)",
      dmg: "Disk image (.dmg)",
    } as Record<string, string>,
    size: (megabytes: string) => `${megabytes} MB`,
    install: "Install",
    store: "Microsoft Store",
    storeBody: "Or install it from the Microsoft Store. Hatoba then updates itself, as with the installer.",
    /** The text on Microsoft's badge in this language. */
    storeBadge: "Download from the Microsoft Store",
    packageManager: "Package manager",
    /** Inline Markdown by the ids of PACKAGE_MANAGERS in consts.ts, each followed by its commands. */
    packages: {
      winget: "Install Hatoba with [winget](https://learn.microsoft.com/windows/package-manager/winget/):",
      scoop:
        "Or install it from the Extras bucket of [Scoop](https://scoop.sh), which then updates it with `scoop update hatoba`:",
      aur: "On Arch Linux and distributions based on it, install [`hatoba-bin`](https://aur.archlinux.org/packages/hatoba-bin) from the AUR with an AUR helper such as yay. It then updates with the rest of the system:",
    } as Record<string, string>,
    sha256: "SHA-256",
    copy: "Copy",
    copied: "Copied",
    checksums: "lists the checksum of every file in the release.",
    allReleases: "All releases",
    source: "Build from source",
    problem: "Something not working?",
    issue: "Open an issue",
  },
  notFound: {
    title: "Page not found",
    body: "There is no page at this address.",
    home: "Go to the home page",
  },
};

export type Messages = typeof en;
