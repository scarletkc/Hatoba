import type { KnownHostRecord } from "./shared";
import { mockLocale } from "./visitor";
import type {
  AvailableUpdate,
  CliActivity,
  ConflictValue,
  ConflictView,
  DeviceView,
  FileEntry,
  ForwardView,
  GroupView,
  HostView,
  ImportCandidate,
  ImportSource,
  KeyView,
  ProxyView,
  QuickTarget,
  SerialHostView,
  ServerStatsView,
  SettingsView,
  SnippetView,
  SyncStatus,
  TelnetHostView,
} from "../types";

const locale = mockLocale();
const say = (en: string, zhText: string, twText: string) =>
  locale === "zh-CN" ? zhText : locale === "zh-TW" ? twText : en;
const MIN = 60_000;
const DAY = 86_400_000;

function ago(ms: number) {
  return Date.now() - ms;
}

function at(month: number, day: number) {
  const d = new Date();
  return new Date(d.getFullYear(), month - 1, day, 10, 0).getTime();
}

export const GROUPS: GroupView[] = [
  { id: "g-tokyo", name: say("Tokyo Prod", "东京生产", "東京生產"), parent_id: null, sort: 0, dashboard: true },
  { id: "g-osaka", name: say("Osaka DB", "大阪数据库", "大阪資料庫"), parent_id: null, sort: 1, dashboard: true },
  { id: "g-staging", name: "Staging", parent_id: null, sort: 2, dashboard: true },
  { id: "g-infra", name: say("Infrastructure", "基础设施", "基礎設施"), parent_id: null, sort: 3, dashboard: true },
  { id: "g-home", name: say("Homelab", "家庭实验室", "家庭實驗室"), parent_id: null, sort: 4, dashboard: true },
];

function host(
  id: string,
  name: string,
  username: string,
  address: string,
  port: number,
  group_id: string,
  tags: string[],
  last: number | null,
  extra: Partial<HostView> = {},
): HostView {
  return {
    id,
    name,
    address,
    port,
    username,
    auth_kind: "key",
    has_password: false,
    key_id: null,
    group_id,
    tags,
    favorite: false,
    sort: 0,
    jump_host_id: null,
    proxy_mode: "device_default",
    proxy_id: null,
    note: "",
    ai_notes: "",
    updated_at: ago(3 * DAY),
    last_connected_at: last,
    os: null,
    show_stats: false,
    dashboard: true,
    env: [],
    ...extra,
  };
}

export const HOSTS: HostView[] = [
  host("h-api-tokyo", "prod-api-tokyo", "deploy", "43.206.118.27", 22, "g-tokyo", ["production", "api"], ago(2 * MIN), {
    os: "ubuntu",
    show_stats: true,
    favorite: true,
    key_id: "k-deploy",
    env: [
      { name: "TZ", value: "Asia/Tokyo" },
      { name: "LANG", value: "en_US.UTF-8" },
    ],
    note: say(
      "Primary API node, deployed via GitHub Actions. Post in #ops before restarting api.service.",
      "主 API 节点，部署走 GitHub Actions。重启 api.service 前先在 #ops 频道说一声。",
      "主 API 節點，部署走 GitHub Actions。重啟 api.service 前先在 #ops 頻道說一聲。",
    ),
  }),
  host(
    "h-bastion",
    "bastion-tokyo",
    "ops",
    "bastion.tky.example.net",
    2222,
    "g-tokyo",
    ["production", "edge"],
    ago(2 * MIN),
    {
      os: "debian",
      favorite: true,
      key_id: "k-bastion",
    },
  ),
  host(
    "h-db-osaka-01",
    "db-osaka-01",
    "postgres",
    "10.24.3.11",
    22,
    "g-osaka",
    ["production", "database"],
    ago(18 * MIN),
    {
      os: "debian",
      favorite: true,
      key_id: "k-dbops",
      jump_host_id: "h-bastion",
      ai_notes: say(
        "PostgreSQL 16 primary, data in /srv/pgdata. Don’t restart postgresql during business hours (09:00–19:00).",
        "PostgreSQL 16 主库，数据目录 /srv/pgdata。工作时间（09:00–19:00）不要重启 postgresql。",
        "PostgreSQL 16 主資料庫，資料目錄 /srv/pgdata。工作時間（09:00–19:00）不要重啟 postgresql。",
      ),
    },
  ),
  host(
    "h-api-tokyo-02",
    "prod-api-tokyo-02",
    "deploy",
    "43.206.118.31",
    22,
    "g-tokyo",
    ["production", "api"],
    ago(40 * MIN),
    {
      os: "ubuntu",
      key_id: "k-deploy",
    },
  ),
  host("h-staging-web", "staging-web-02", "ubuntu", "172.31.40.8", 22, "g-staging", ["staging"], ago(70 * MIN), {
    os: "ubuntu",
    key_id: "k-deploy",
  }),
  host(
    "h-db-osaka-02",
    "db-osaka-02",
    "postgres",
    "10.24.3.12",
    22,
    "g-osaka",
    ["production", "database"],
    ago(DAY + 2 * MIN),
    {
      key_id: "k-dbops",
      jump_host_id: "h-bastion",
    },
  ),
  host("h-staging-worker", "staging-worker-01", "ubuntu", "172.31.40.15", 22, "g-staging", ["staging"], at(10, 5), {
    os: "ubuntu",
    key_id: "k-deploy",
  }),
  host("h-ci", "ci-runner-01", "runner", "192.168.50.21", 22, "g-infra", ["ci"], at(10, 3), {
    os: "windows",
    auth_kind: "password",
    has_password: true,
  }),
  host("h-edge-sg", "edge-sg-cache", "root", "159.89.204.73", 22, "g-infra", ["edge"], at(9, 24), {
    auth_kind: "ask",
    proxy_mode: "proxy",
    proxy_id: "p-office",
  }),
  host("h-nas", "homelab-nas", "admin", "nas.local", 22, "g-home", ["personal"], at(9, 12), {
    os: "freebsd",
    favorite: true,
    key_id: "k-homelab",
  }),
  host("h-pihole", "pi-hole", "pi", "192.168.1.53", 22, "g-home", ["personal"], at(8, 30), {
    os: "raspbian",
    auth_kind: "password",
    has_password: true,
  }),
];

export const SERIAL_HOSTS: SerialHostView[] = [
  {
    id: "s-edge-rt",
    name: "edge-router-console",
    baud_rate: 9600,
    data_bits: 8,
    parity: "none",
    stop_bits: 1,
    flow_control: "none",
    serial_port: "COM3",
    group_id: "g-infra",
    tags: ["network"],
    favorite: false,
    sort: 0,
    note: "",
    ai_notes: "",
    updated_at: ago(5 * DAY),
    last_connected_at: ago(5 * DAY),
  },
  {
    // Synced from another device, so this one has no port for it yet.
    id: "s-devboard",
    name: "esp32-devboard",
    baud_rate: 115200,
    data_bits: 8,
    parity: "none",
    stop_bits: 1,
    flow_control: "none",
    serial_port: null,
    group_id: null,
    tags: [],
    favorite: false,
    sort: 0,
    note: "",
    ai_notes: "",
    updated_at: ago(8 * DAY),
    last_connected_at: null,
  },
];

export const TELNET_HOSTS: TelnetHostView[] = [
  {
    id: "t-core-sw",
    name: "core-sw1",
    address: "10.0.0.2",
    port: 23,
    username: "admin",
    has_password: true,
    group_id: "g-infra",
    tags: ["network"],
    favorite: false,
    sort: 0,
    proxy_mode: "device_default",
    proxy_id: null,
    note: say(
      "Core switch in the rack; Telnet only.",
      "机房核心交换机，只开了 Telnet。",
      "機房核心交換器，只開了 Telnet。",
    ),
    ai_notes: "",
    updated_at: ago(3 * DAY),
    last_connected_at: ago(3 * DAY),
  },
  {
    id: "t-console",
    name: "console-srv",
    address: "10.0.0.9",
    port: 2001,
    username: "",
    has_password: false,
    group_id: "g-infra",
    tags: ["network"],
    favorite: false,
    sort: 0,
    proxy_mode: "device_default",
    proxy_id: null,
    note: "",
    ai_notes: "",
    updated_at: ago(20 * DAY),
    last_connected_at: null,
  },
];

export const PROXIES: ProxyView[] = [
  {
    id: "p-clash",
    name: "Clash",
    kind: "socks5",
    address: "127.0.0.1",
    port: 7890,
    username: "",
    has_password: false,
    host_ids: [],
    updated_at: ago(5 * DAY),
  },
  {
    id: "p-office",
    name: say("Office proxy", "办公室代理", "辦公室代理"),
    kind: "http",
    address: "proxy.corp.example.com",
    port: 3128,
    username: "kc",
    has_password: true,
    host_ids: [],
    updated_at: ago(12 * DAY),
  },
];

export const PROBE: Record<string, boolean> = {
  "h-edge-sg": false,
  "h-pihole": false,
  "h-staging-web": false,
};

export const FAILING_HOSTS = new Set(["h-staging-web"]);

export const RECENT_TARGETS: QuickTarget[] = [
  { address: "10.0.8.21", port: 22, username: "root" },
  { address: "raspberrypi.local", port: 22, username: "pi" },
  { address: "build-runner.internal", port: 2222, username: "ci" },
];

export const KEYS: KeyView[] = [
  {
    id: "k-deploy",
    name: "deploy-ed25519",
    algorithm: "ed25519",
    bits: 256,
    public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHk2pQ8vXfR3mN0sLwT7eJ1cYb9GdUa4KoZq5hVr2Rz9 deploy@hatoba",
    fingerprint: "SHA256:4f9KxPq2mW7vZt1nRcL8yE3hJ0aDsUoB6gNiTkVfXw",
    comment: "deploy@hatoba",
    has_passphrase: true,
    created_at: at(3, 14),
    updated_at: at(3, 14),
    used_by: [],
  },
  {
    id: "k-dbops",
    name: "db-ops-ed25519",
    algorithm: "ed25519",
    bits: 256,
    public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM3TzR8vWcQe1pYk7dLx0aN2bG5hJfU9sVr4Kq1La1Lw db-ops@hatoba",
    fingerprint: "SHA256:Qm3TzR8vWcYk7dLx0aN2bG5hJfU9sVr4Kqa1Lw0E",
    comment: "db-ops@hatoba",
    has_passphrase: false,
    created_at: at(5, 2),
    updated_at: at(5, 2),
    used_by: [],
  },
  {
    id: "k-bastion",
    name: "bastion-rsa",
    algorithm: "rsa",
    bits: 4096,
    public_key: "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQC9hLpWd2cJe… ops@bastion",
    fingerprint: "SHA256:9hLpWd2cJeR4tXa8Vn3QmK0sB7uZyE6oYx7MZo",
    comment: "ops@bastion",
    has_passphrase: false,
    created_at: new Date(2025, 10, 20).getTime(),
    updated_at: new Date(2025, 10, 20).getTime(),
    used_by: [],
  },
  {
    id: "k-homelab",
    name: "homelab-ecdsa",
    algorithm: "ecdsa",
    bits: 256,
    public_key: "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBc0Vn5RsEu admin@nas",
    fingerprint: "SHA256:c0Vn5RsEuBq2Lm8Ty4Wd1Zx7Pa3Hj6Kq4Ghd",
    comment: "admin@nas",
    has_passphrase: false,
    created_at: new Date(2024, 7, 9).getTime(),
    updated_at: new Date(2024, 7, 9).getTime(),
    used_by: [],
  },
  {
    id: "k-github",
    name: "github-signing",
    algorithm: "ed25519",
    bits: 256,
    public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIUe7bJ2xNoLpT3fRk mika@github",
    fingerprint: "SHA256:Ue7bJ2xNoL8Qw5Rt1Yh4Mz9Vc2Bn6XpT3fRk",
    comment: "mika@github",
    has_passphrase: false,
    created_at: at(9, 30),
    updated_at: at(9, 30),
    used_by: [],
  },
];

export function knownHost(
  id: string,
  host: string,
  port: number,
  key_type: string,
  key: string,
  trusted: number,
): KnownHostRecord {
  const prefix: Record<string, string> = {
    "ssh-ed25519": "AAAAC3NzaC1lZDI1NTE5AAAAI",
    "ecdsa-sha2-nistp256": "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBB",
    "ssh-rsa": "AAAAB3NzaC1yc2EAAAADAQABAAABgQ",
  };
  return {
    id,
    host,
    port,
    key_type,
    public_key: `${key_type} ${prefix[key_type]}${key}`,
    fingerprint: `SHA256:${key.slice(0, 43)}`,
    trusted_at: trusted,
  };
}

/** Every saved SSH host but homelab-nas, which shows the first-connection prompt, and the recent quick connections. */
export const KNOWN_HOSTS: KnownHostRecord[] = [
  knownHost(
    "kh-bastion",
    "bastion.tky.example.net",
    2222,
    "ssh-ed25519",
    "Bq7Rk2mWx9TzL4vN0aYc3HdJ8pUe6sFiGo1QwEr5Kt",
    at(3, 2),
  ),
  knownHost("kh-api", "43.206.118.27", 22, "ssh-ed25519", "Lm4Qz8vWc1YkR7dTx0aN2bG5hJfU9sVr3KpE6oHi2n", at(3, 14)),
  knownHost(
    "kh-api-ecdsa",
    "43.206.118.27",
    22,
    "ecdsa-sha2-nistp256",
    "Xp2Lw7Rd4Tn9Kc1Vb6Mz3Qh8Jf5Gs0Ae4Ny7Uo2Ik9",
    at(3, 14),
  ),
  knownHost("kh-api-02", "43.206.118.31", 22, "ssh-ed25519", "Hd3Ns8Kq1Wv6Zb4Xm9Lc2Rt7Py5Fg0Ju3Ea8Oi6Tk1", at(4, 9)),
  knownHost("kh-db-01", "10.24.3.11", 22, "ssh-ed25519", "Ty6Gb1Mv8Rk3Nx5Qc0Lw2Zd9Hs4Jp7Fa1Ue6Oi3Kn8", at(5, 2)),
  knownHost("kh-staging", "172.31.40.8", 22, "ssh-ed25519", "Wc9Nq4Ls2Kd7Vm1Xb6Rt3Hz8Jy5Pf0Ga2Ue9Oi4Tn7", at(6, 18)),
  knownHost(
    "kh-pihole",
    "192.168.1.53",
    22,
    "ecdsa-sha2-nistp256",
    "Qd1Rk7Mv3Wn9Lb5Xc2Zt8Hs4Jp6Fy0Ga3Ue7Oi1Tk5",
    at(8, 30),
  ),
  knownHost("kh-db-02", "10.24.3.12", 22, "ssh-ed25519", "zj7lXjlRnVpBoccI6tSu8CNbFue3VLM6fLDCOeoa97q", at(5, 2)),
  knownHost(
    "kh-staging-worker",
    "172.31.40.15",
    22,
    "ssh-ed25519",
    "Hx3AbUvQZEd4MIiNXNWTw2G0w7yXfiCA1BqbglYTkZb",
    at(6, 18),
  ),
  knownHost(
    "kh-ci",
    "192.168.50.21",
    22,
    "ecdsa-sha2-nistp256",
    "EIJXFZu9WPw3R8gmmFECEqz1GFkrf1AbaWSwdejxxjn",
    at(7, 21),
  ),
  knownHost("kh-edge", "159.89.204.73", 22, "ssh-ed25519", "L6YQpAukYm2k1LdE7c2AKm0rqyuKQKd5fKoaE5yiyJy", at(9, 1)),
  knownHost("kh-pi", "raspberrypi.local", 22, "ssh-ed25519", "6zCpT2PMEWu8JBmMabbucCCxEV0yypBPhT89jgCIdat", at(9, 28)),
  knownHost(
    "kh-runner",
    "build-runner.internal",
    2222,
    "ssh-ed25519",
    "ik4W5ipubpF1U6Mf995Tw2k3DLhLO7MP7asjOStG3yD",
    at(10, 12),
  ),
  knownHost("kh-quick", "10.0.8.21", 22, "ssh-ed25519", "Uf8Jm2Rq6Kv1Wb9Nx4Lc7Zd3Ht5Ps0Ga8Ye2Oi6Tn4", at(10, 7)),
  knownHost(
    "kh-old",
    "203.0.113.40",
    22,
    "ssh-rsa",
    "Ne4Vx9Lq2Rm7Kc1Wb5Zt8Hd3Jp6Fs0Ga4Uy9Oi2Tk7",
    new Date(2025, 1, 11).getTime(),
  ),
];

/** What the mock reads as an OpenSSH known_hosts file; ids and dates are filled in on import. */
export const KNOWN_HOSTS_FILE: KnownHostRecord[] = [
  knownHost("", "github.com", 22, "ssh-ed25519", "uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s", 0),
  knownHost("", "github.com", 22, "ecdsa-sha2-nistp256", "p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM", 0),
  knownHost("", "github.com", 22, "ssh-rsa", "4ijGn5xRCbYn6Ut8Q4kQx2PZ9Lw1Hd7Vb3Jy0Kc6Fs2", 0),
  knownHost("", "gitlab.com", 22, "ssh-ed25519", "eUXGGm1YGsMAS7vkcx6JOJdOGHPem5gQp4taiCfCLB8", 0),
  knownHost("", "bastion.tky.example.net", 2222, "ssh-ed25519", "Bq7Rk2mWx9TzL4vN0aYc3HdJ8pUe6sFiGo1QwEr5Kt", 0),
  knownHost("", "43.206.118.27", 22, "ssh-ed25519", "Lm4Qz8vWc1YkR7dTx0aN2bG5hJfU9sVr3KpE6oHi2n", 0),
  knownHost("", "10.24.3.11", 22, "ssh-ed25519", "Pk3Wd8Ls1Nq6Vb9Xm4Rt2Hz7Jy5Gf0Ca3Ue8Oi1Tn6", 0),
  knownHost("", "10.24.3.12", 22, "ssh-ed25519", "Rf6Hn1Kq8Wv3Zb5Xm0Lc9Rt2Py7Fg4Ju6Ea1Oi3Tk8", 0),
  knownHost("", "192.168.1.20", 22, "ecdsa-sha2-nistp256", "Gb2Mv7Rk4Nx9Qc1Lw6Zd3Hs8Jp5Fa0Ue2Oi7Kn4Ty1", 0),
  knownHost("", "fe80::1c2b:3aff:fe4d:5e6f", 22, "ssh-ed25519", "Jm9Rq3Kv6Wb1Nx8Lc4Zd7Ht2Ps5Ga0Ye3Oi9Tn6Uf2", 0),
];

/** Hashed names that match no saved host, and other entries, that the mock file leaves out. */
export const KNOWN_HOSTS_FILE_LEFT_OUT = { hashed: 3, skipped: 2 };

export const SNIPPETS: SnippetView[] = [
  {
    id: "sn-disk",
    name: say("Check disk usage", "查看磁盘用量", "查看磁碟用量"),
    command: "df -h && du -sh /var/* | sort -h | tail",
    tags: ["disk"],
  },
  {
    id: "sn-nginx",
    name: say("Reload nginx", "重新加载 nginx", "重新載入 nginx"),
    command: "sudo nginx -t && sudo systemctl reload nginx",
    tags: ["nginx", "web"],
  },
  {
    id: "sn-deploy",
    name: say("Deploy the API", "部署 API", "部署 API"),
    command: "cd /srv/api\ngit pull --ff-only\ndocker compose up -d --build",
    tags: ["docker", "deploy", "api"],
  },
];

export const FORWARDS: ForwardView[] = [
  {
    id: "f-pg",
    host_id: "h-db-osaka-01",
    name: "Postgres",
    kind: "local",
    bind_address: "127.0.0.1",
    bind_port: 15432,
    dest_host: "127.0.0.1",
    dest_port: 5432,
    auto_start: true,
  },
  {
    id: "f-grafana",
    host_id: "h-api-tokyo",
    name: "Grafana dashboards",
    kind: "local",
    bind_address: "127.0.0.1",
    bind_port: 3000,
    dest_host: "grafana.internal",
    dest_port: 3000,
    auto_start: false,
  },
  {
    id: "f-webhook",
    host_id: "h-api-tokyo",
    name: "",
    kind: "remote",
    bind_address: "localhost",
    bind_port: 8080,
    dest_host: "localhost",
    dest_port: 5173,
    auto_start: false,
  },
  {
    id: "f-socks",
    host_id: "h-api-tokyo",
    name: "",
    kind: "dynamic",
    bind_address: "127.0.0.1",
    bind_port: 1080,
    dest_host: "",
    dest_port: 0,
    auto_start: false,
  },
];

export const SETTINGS: SettingsView = {
  terminal: {
    font_family: "Cascadia Mono",
    font_size: 13,
    theme: "dark",
    dark_scheme: null,
    light_scheme: null,
    cursor_style: "block",
    scrollback: 10000,
    right_click: "copy_paste",
    confirm_multiline_paste: true,
    suggest_commands: true,
  },
};

export const COMMAND_HISTORY: string[] = [
  "git status",
  "docker compose ps",
  "systemctl status nginx",
  "tail -f /var/log/nginx/access.log",
  "df -h",
  "ls -la",
];

export const SERVER_HISTORY: string[] = [
  "journalctl -u nginx --since today",
  "cd /srv/www && git pull",
  "git status",
  "htop",
];

export const SERVER_COMMANDS: string[] = [
  "apt",
  "cat",
  "curl",
  "docker",
  "git",
  "grep",
  "htop",
  "journalctl",
  "kubectl",
  "ls",
  "lsblk",
  "nginx",
  "rsync",
  "systemctl",
  "tail",
  "vim",
];

/** As Rust writes it, for a computer on Windows. */
export const USAGE_REPORT = {
  version: "0.9.4",
  os: "windows",
  distribution: null,
  os_version: "11",
  arch: "x86_64",
  install: "nsis",
  language: "en",
  system_language: "en",
  in_use_for: "under_6_months",
  first_this_week: false,
  first_this_month: false,
  last_day_used: { features: ["ssh", "sftp", "ai"], ai_providers: ["anthropic"], servers: ["ubuntu", "other"] },
};

export const AVAILABLE_UPDATE: AvailableUpdate = {
  version: "0.2.0",
  notes: [
    "## Signed updates",
    "Hatoba now downloads and installs new versions from **Settings → About**, and checks each installer's signature before it runs.",
    "## Changelog",
    "Changes since v0.1.0:",
    "### Features",
    "- **desktop:** install signed updates from the About page ([#58](https://github.com/scarletkc/Hatoba/pull/58))\n- **desktop:** quick connect from the hosts search field ([#53](https://github.com/scarletkc/Hatoba/pull/53))",
    "### Fixes",
    "- **ai:** record tools/list_changed before the answer that follows it ([#54](https://github.com/scarletkc/Hatoba/pull/54))",
    "<details>\n<summary>Other changes</summary>",
    "- ci: sign the updater artifacts ([#55](https://github.com/scarletkc/Hatoba/pull/55))\n- docs: describe the update flow ([#56](https://github.com/scarletkc/Hatoba/pull/56))",
    "</details>",
    "[Full diff](https://github.com/scarletkc/Hatoba/compare/v0.1.0...v0.2.0)",
  ].join("\n\n"),
  published_at: ago(3 * DAY),
  release_url: "https://github.com/scarletkc/Hatoba/releases/tag/v0.2.0",
};

export function cliActivity(): CliActivity[] {
  const entry = (
    id: string,
    kind: CliActivity["kind"],
    host: string,
    detail: string,
    at: number,
    rest: Partial<CliActivity>,
  ): CliActivity => ({
    id,
    kind,
    host_id: HOSTS.find((h) => h.name === host)?.id ?? host,
    host_name: host,
    detail,
    started_at: ago(at),
    state: "done",
    status: null,
    error: null,
    ...rest,
  });
  return [
    entry("4", "exec", "prod-api-tokyo", "journalctl -u api.service -n 200 --no-pager", 0, { state: "running" }),
    entry("3", "upload", "prod-api-tokyo", "/home/demo/src/api/dist/api.tar.gz → /tmp/", 3 * MIN, {}),
    entry("2", "exec", "prod-api-tokyo", "systemctl status api.service --no-pager", 4 * MIN, { status: 3 }),
    entry("1", "exec", "db-osaka-01", "psql -c 'select count(*) from orders'", 6 * MIN, {
      state: "failed",
      error: "db-osaka-01 has no saved password. Run the command without --no-prompt to enter it in Hatoba.",
    }),
  ];
}

export const BUNDLED_WORKER = "0.2.0";

export function syncStatus(): SyncStatus {
  return {
    kind: "worker",
    endpoint: "hatoba-sync.mika-dev.workers.dev",
    database: "hatoba · APAC",
    state: "idle",
    last_synced_at: ago(2 * MIN),
    pending: 0,
    conflicts: 0,
    auto_sync: true,
    message: null,
    counts: { hosts: HOSTS.length, keys: KEYS.length, groups: GROUPS.length },
    worker: { version: BUNDLED_WORKER, update: null },
    self_hosted: false,
    too_large: [],
  };
}

export const DEVICES: DeviceView[] = [
  {
    device_id: "d-1",
    name: "ThinkPad X1 Carbon",
    platform: "Windows 11",
    created_at: at(3, 1),
    last_seen: ago(0),
    current: true,
  },
  {
    device_id: "d-2",
    name: say("Mac mini · Office", "Mac mini · 办公室", "Mac mini · 辦公室"),
    platform: "macOS 15.3",
    created_at: at(3, 2),
    last_seen: ago(2 * 60 * MIN),
    current: false,
  },
  {
    device_id: "d-3",
    name: "MacBook Pro 14″",
    platform: "macOS 15.4",
    created_at: at(4, 2),
    last_seen: ago(3 * DAY),
    current: false,
  },
  {
    device_id: "d-4",
    name: "fedora-ws",
    platform: "Fedora 41",
    created_at: at(5, 2),
    last_seen: at(9, 21),
    current: false,
  },
];

const text = (value: string): ConflictValue => ({ kind: "text", value });
const choice = (value: string): ConflictValue => ({ kind: "choice", value });

export const CONFLICTS: ConflictView[] = [
  {
    id: 1,
    item_id: "h-api-tokyo",
    item_type: "host",
    item_name: "prod-api-tokyo",
    resolution: "local_won",
    local_updated_at: ago(30 * MIN),
    remote_updated_at: ago(56 * MIN),
    local_deleted: false,
    remote_deleted: false,
    fields: [
      { field: "port", local: text("22"), remote: text("2222") },
      { field: "password", local: null, remote: null },
      { field: "jump_host", local: text("bastion-tokyo"), remote: null },
      { field: "proxy", local: text(say("Office proxy", "办公室代理", "辦公室代理")), remote: { kind: "deleted" } },
    ],
    created_at: ago(20 * MIN),
  },
  {
    id: 2,
    item_id: "k-dbops",
    item_type: "key",
    item_name: "db-ops-2026",
    resolution: "modified_won",
    local_updated_at: ago(DAY - 3 * 60 * MIN),
    remote_updated_at: ago(DAY + 2 * 60 * MIN),
    local_deleted: false,
    remote_deleted: true,
    fields: [
      { field: "state", local: choice("modified"), remote: choice("deleted") },
      { field: "name", local: text("db-ops-2026"), remote: null },
    ],
    created_at: ago(DAY),
  },
  {
    id: 3,
    item_id: "settings",
    item_type: "settings",
    item_name: "settings",
    resolution: "remote_won",
    local_updated_at: ago(DAY + 40 * MIN),
    remote_updated_at: ago(DAY + 10 * MIN),
    local_deleted: false,
    remote_deleted: false,
    fields: [
      { field: "font_size", local: text("13"), remote: text("15") },
      { field: "dark_scheme", local: choice(""), remote: choice("nord") },
      {
        field: "custom_instructions",
        local: text(
          say("Explain a command before running it.", "执行命令前先说明它的作用。", "執行命令前先說明它的作用。"),
        ),
        remote: text(
          Array.from({ length: 12 }, (_, i) =>
            say(
              `${i + 1}. Check disk space before writing to a server.`,
              `${i + 1}. 写入服务器前先检查磁盘空间。`,
              `${i + 1}. 寫入伺服器前先檢查磁碟空間。`,
            ),
          ).join("\n"),
        ),
      },
      { field: "memory", local: { kind: "flag", value: true }, remote: { kind: "flag", value: false } },
    ],
    created_at: ago(DAY),
  },
  {
    id: 4,
    item_id: "f-grafana",
    item_type: "forward",
    item_name: "Grafana dashboards",
    resolution: "remote_won",
    local_updated_at: ago(2 * DAY + 90 * MIN),
    remote_updated_at: ago(2 * DAY + 5 * MIN),
    local_deleted: false,
    remote_deleted: false,
    fields: [
      { field: "local_address", local: text("127.0.0.1:3001"), remote: text("127.0.0.1:3000") },
      { field: "auto_start", local: { kind: "flag", value: true }, remote: { kind: "flag", value: false } },
    ],
    created_at: ago(2 * DAY),
  },
];

export const HOME_FILES: FileEntry[] = [
  { name: ".cache", dir: true },
  { name: ".ssh", dir: true },
  { name: "backups", dir: true },
  { name: ".bashrc", size: 3771 },
  { name: ".profile", size: 807 },
  { name: "notes.md", size: 1290 },
].map((f) => file("/home/deploy", f));

export const API_FILES: FileEntry[] = [
  { name: ".github", dir: true, date: "10/02" },
  { name: "migrations", dir: true, date: "10/06" },
  { name: "src", dir: true, date: "10/08" },
  { name: "target", dir: true, date: "10/08" },
  { name: ".env.production", size: 612, date: "09/28" },
  { name: "Cargo.lock", size: 84 * 1024, date: "10/07" },
  { name: "Cargo.toml", size: 2150, date: "10/07" },
  { name: "Dockerfile", size: 1330, date: "09/30" },
  { name: "README.md", size: 3480, date: "08/19" },
  { name: "wrangler.toml", size: 418, date: "10/01" },
].map((f) => file("/srv/api", f));

function file(dir: string, f: { name: string; dir?: boolean; size?: number; date?: string }): FileEntry {
  const [m, d] = (f.date ?? "10/08").split("/").map(Number);
  return {
    name: f.name,
    path: `${dir}/${f.name}`,
    is_dir: !!f.dir,
    is_symlink: false,
    size: f.size ?? 4096,
    modified: at(m, d),
    permissions: f.dir ? "drwxr-xr-x" : f.name.startsWith(".env") ? "-rw-------" : "-rw-r--r--",
  };
}

const GIB = 1024 ** 3;

export interface StatsProfile {
  cpus: number;
  memGib: number;
  cpu: number;
  mem: number;
  disks: [string, number, number][];
  uptimeDays: number;
  interval: number;
}

const DEFAULT_PROFILE: StatsProfile = {
  cpus: 4,
  memGib: 8,
  cpu: 18,
  mem: 0.46,
  disks: [
    ["/", 31, 80],
    ["/boot", 0.2, 1],
  ],
  uptimeDays: 12,
  interval: 2,
};

export function mockStats(profile: Partial<StatsProfile> = {}): (first: boolean) => ServerStatsView {
  const p = { ...DEFAULT_PROFILE, ...profile };
  const walk = (v: number, step: number, min: number, max: number) =>
    Math.min(max, Math.max(min, v + (Math.random() - 0.5) * step));
  let cpu = p.cpu;
  let mem = p.mem;
  let rx = 180_000;
  let tx = 42_000;
  let rxTotal = 412 * GIB;
  let txTotal = 96 * GIB;
  let uptime = p.uptimeDays * 86_400 + 3 * 3600 + 17 * 60;
  const mounts = p.disks.map(([mount_point, used, total], i) => ({
    source: i === 0 ? "/dev/sda1" : `/dev/sd${String.fromCharCode(98 + i)}1`,
    mount_point,
    total: total * GIB,
    used: used * GIB,
    available: Math.max(0, total * 0.95 - used) * GIB,
  }));
  return (first) => {
    cpu = walk(cpu, 16, 2, 97);
    mem = walk(mem, 0.012, Math.max(0.05, p.mem - 0.1), Math.min(0.99, p.mem + 0.1));
    rx = walk(rx, 120_000, 8_000, 900_000);
    tx = walk(tx, 30_000, 2_000, 200_000);
    if (!first) {
      uptime += p.interval;
      rxTotal += rx * p.interval;
      txTotal += tx * p.interval;
    }
    const burst = Math.random() < 0.08;
    const load = (cpu / 100) * p.cpus;
    return {
      cpu_percent: first ? null : Math.round((burst ? Math.min(99, cpu + 35) : cpu) * 10) / 10,
      cpus: p.cpus,
      load: [Math.round(load * 100) / 100, Math.round(load * 80) / 100, Math.round(load * 60) / 100],
      mem_total: p.memGib * GIB,
      mem_used: Math.round(mem * p.memGib * GIB),
      swap_total: 2 * GIB,
      swap_used: Math.round(0.06 * GIB),
      net_rx_rate: first ? null : Math.round(burst ? rx * 9 : rx),
      net_tx_rate: first ? null : Math.round(tx),
      net_interfaces: ["eth0"],
      disk_total: mounts[0].total,
      disk_used: mounts[0].used,
      disk_available: mounts[0].available,
      uptime_secs: uptime,
      net_rx_total: Math.round(rxTotal),
      net_tx_total: Math.round(txTotal),
      mounts: mounts.map((m) => ({ ...m })),
    };
  };
}

type Candidate = Omit<ImportCandidate, "exists">;

const candidate = (c: Partial<Candidate> & Pick<Candidate, "id" | "address">): Candidate => ({
  name: c.id,
  port: 22,
  username: "root",
  folder: null,
  identity_file: null,
  identity_file_found: false,
  kept_key: null,
  jump: null,
  proxy: null,
  skipped_proxy: null,
  ...c,
});

/** The one with a passphrase, which an import skips. */
export const LOCKED_KEY_FILE = "~/.ssh/build_ed25519";

export function importCandidates(source: ImportSource): Candidate[] {
  const prod = say("Production", "生产", "生產");
  switch (source) {
    case "ssh_config":
      return [
        candidate({
          id: "github-runner",
          address: "10.0.4.20",
          username: "runner",
          identity_file: "~/.ssh/id_ed25519",
          identity_file_found: true,
        }),
        candidate({
          id: "bastion-tokyo",
          address: "bastion.tky.example.net",
          port: 2222,
          username: "ops",
          identity_file: "~/.ssh/id_ed25519",
          identity_file_found: true,
        }),
        candidate({
          id: "minecraft",
          address: "mc.example.org",
          username: "mc",
          identity_file: "~/.ssh/mc_rsa",
          jump: "bastion-tokyo",
        }),
        candidate({
          id: "build-arm",
          address: "10.0.4.31",
          username: "ci",
          identity_file: LOCKED_KEY_FILE,
          identity_file_found: true,
        }),
        candidate({
          id: "lab-gpu",
          address: "gpu.lab.internal",
          username: "kc",
          skipped_proxy: "ProxyCommand nc -X 5 -x 127.0.0.1:7890 %h %p",
        }),
      ];
    case "xshell":
    case "finalshell":
      return [
        candidate({ id: "web-01", address: "10.10.1.11", folder: `${prod} / Web` }),
        candidate({ id: "web-02", address: "10.10.1.12", folder: `${prod} / Web` }),
        candidate({
          id: "mysql-master",
          address: "10.10.2.5",
          port: 2222,
          username: "dba",
          folder: `${prod} / DB`,
          kept_key: source === "xshell" ? "id_rsa_2048" : "",
        }),
        candidate({
          id: "staging",
          address: "staging.example.cn",
          username: "deploy",
          folder: say("Staging", "测试", "測試"),
        }),
        candidate({
          id: "bastion-tokyo",
          address: "bastion.tky.example.net",
          port: 2222,
          username: "ops",
          skipped_proxy: source === "xshell" ? "Xshell proxy office" : null,
        }),
      ];
    case "mobaxterm":
      return [
        candidate({
          id: "Lab\\gpu-01",
          name: "gpu-01",
          address: "gpu01.lab.internal",
          username: "kc",
          folder: "Lab",
          identity_file: "C:\\Users\\demo\\.ssh\\id_ed25519",
          identity_file_found: true,
          jump: "jump@bastion.lab.internal:22",
        }),
        candidate({
          id: "Lab\\gpu-02",
          name: "gpu-02",
          address: "gpu02.lab.internal",
          username: "kc",
          folder: "Lab",
          identity_file: "C:\\Users\\demo\\.ssh\\id_ed25519",
          identity_file_found: true,
          jump: "jump@bastion.lab.internal:22",
        }),
        candidate({ id: "nas", address: "192.168.1.20", username: "admin", proxy: "SOCKS5 127.0.0.1:1080" }),
      ];
    case "putty":
      return [
        candidate({ id: "router", address: "192.168.1.1", username: "admin" }),
        candidate({
          id: "vps-la",
          address: "203.0.113.40",
          identity_file: "C:\\Users\\demo\\keys\\vps.ppk",
          identity_file_found: true,
        }),
        candidate({ id: "old-box", address: "10.0.9.9", skipped_proxy: "SOCKS4 proxy 10.0.0.1:1080" }),
      ];
    case "securecrt":
      return [
        candidate({
          id: "Jump/bastion",
          name: "bastion",
          address: "bastion.example.net",
          username: "ops",
          folder: "Jump",
        }),
        candidate({
          id: "HQ/Core/core-sw1",
          name: "core-sw1",
          address: "10.1.1.1",
          username: "admin",
          folder: "HQ / Core",
          jump: "bastion",
        }),
        candidate({
          id: "HQ/Core/core-sw2",
          name: "core-sw2",
          address: "10.1.1.2",
          username: "admin",
          folder: "HQ / Core",
          jump: "bastion",
        }),
        candidate({
          id: "HQ/Servers/web-01",
          name: "web-01",
          address: "10.1.2.11",
          username: "deploy",
          folder: "HQ / Servers",
          identity_file: "C:\\Users\\demo\\Documents\\keys\\web.ppk",
          identity_file_found: true,
        }),
        candidate({
          id: "Lab/lab-rtr",
          name: "lab-rtr",
          address: "192.168.50.1",
          folder: "Lab",
          skipped_proxy: "SecureCRT firewall Lab SOCKS",
        }),
      ];
    case "tabby":
      return [
        candidate({ id: "ssh:custom:bastion:1", name: "bastion", address: "bastion.example.org", username: "jump" }),
        candidate({
          id: "ssh:custom:api:1",
          name: "api",
          address: "10.20.0.8",
          username: "deploy",
          folder: "Work / API",
          jump: "bastion",
        }),
        candidate({
          id: "ssh:custom:home:1",
          name: "home-server",
          address: "home.example.net",
          port: 2200,
          username: "kc",
          identity_file: "~/.ssh/id_ed25519",
          identity_file_found: true,
        }),
      ];
  }
}

export function importLocation(source: ImportSource, platform: string): string | null {
  const windows = platform === "windows";
  switch (source) {
    case "ssh_config":
      return windows ? "C:\\Users\\demo\\.ssh\\config" : "/home/demo/.ssh/config";
    case "xshell":
      return windows ? "C:\\Users\\demo\\Documents\\NetSarang Computer\\8\\Xshell\\Sessions" : null;
    case "finalshell":
      return windows ? "C:\\Users\\demo\\AppData\\Local\\finalshell\\conn" : "/home/demo/.finalshell/conn";
    case "mobaxterm":
      return windows ? "C:\\Users\\demo\\AppData\\Roaming\\MobaXterm\\MobaXterm.ini" : null;
    case "putty":
      return windows ? "HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions" : null;
    case "securecrt":
      return windows
        ? "C:\\Users\\demo\\AppData\\Roaming\\VanDyke\\Config\\Sessions"
        : "/home/demo/.vandyke/SecureCRT/Config/Sessions";
    case "tabby":
      return windows ? "C:\\Users\\demo\\AppData\\Roaming\\tabby\\config.yaml" : "/home/demo/.config/tabby/config.yaml";
  }
}
