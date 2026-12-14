import { api } from "@/ipc/api";

export interface PathEntry {
  name: string;
  is_dir: boolean;
}

const MAX_FOLDERS = 20;
const FRESH_MS = 10_000;

function endsInQuote(typed: string): boolean {
  let quote: string | null = null;
  for (let i = 0; i < typed.length; i++) {
    const c = typed[i];
    if (c === "\\" && quote !== "'") i++;
    else if (quote !== null) quote = c === quote ? null : quote;
    else if (c === "'" || c === '"') quote = c;
  }
  return quote !== null;
}

export function pathWord(typed: string): { folder: string; prefix: string } | null {
  if (endsInQuote(typed)) return null;
  const word = /(?:^|\s)((?:[^\s\\]|\\.)*)$/u.exec(typed)?.[1];
  if (!word || !/^~?\//u.test(word)) return null;
  if (/[$`*?"'[\]{}();&|<>]/u.test(word.replace(/\\./gu, ""))) return null;
  const path = word.replace(/\\(.)/gu, "$1");
  const end = path.lastIndexOf("/") + 1;
  return end === path.length ? null : { folder: path.slice(0, end), prefix: path.slice(end) };
}

export function pathRest(prefix: string, entries: readonly PathEntry[]): string | null {
  let best: PathEntry | null = null;
  for (const entry of entries) {
    if (!entry.name.startsWith(prefix) || /\p{Cc}/u.test(entry.name)) continue;
    if (best === null || entry.name.length < best.name.length) best = entry;
  }
  if (best === null) return null;
  const rest = best.name.slice(prefix.length) + (best.is_dir ? "/" : "");
  return rest === "" ? null : rest.replace(/[^\p{L}\p{N}_@%+=:,./~-]/gu, "\\$&");
}

export class PathLister {
  private sid: string | null = null;
  private home: string | null = null;
  /** Asked once per connection: a server that refuses SFTP or times out gets nothing more on it. */
  private homeAsked = false;
  private readonly folders = new Map<string, { entries: readonly PathEntry[]; at: number }>();
  private readonly loading = new Set<string>();

  constructor(private readonly onChange: () => void) {}

  connected(sid: string | null) {
    this.sid = sid;
    this.home = null;
    this.homeAsked = false;
    this.folders.clear();
    this.loading.clear();
  }

  rest(typed: string): string | null {
    if (this.sid === null) return null;
    const word = pathWord(typed);
    if (!word) return null;
    this.askHome(this.sid);
    if (this.home === null) return null;
    const folder = word.folder.startsWith("~/") ? this.home.replace(/\/$/u, "") + word.folder.slice(1) : word.folder;
    const known = this.folders.get(folder);
    if (!known || Date.now() - known.at > FRESH_MS) this.list(this.sid, folder);
    return known ? pathRest(word.prefix, known.entries) : null;
  }

  private askHome(sid: string) {
    if (this.homeAsked) return;
    this.homeAsked = true;
    api.sftp_home(sid).then(
      (home) => {
        if (sid !== this.sid) return;
        this.home = home;
        this.onChange();
      },
      () => {},
    );
  }

  private list(sid: string, folder: string) {
    if (this.loading.has(folder)) return;
    this.loading.add(folder);
    const done = (entries: readonly PathEntry[]) => {
      if (sid !== this.sid) return;
      this.loading.delete(folder);
      this.folders.delete(folder);
      if (this.folders.size >= MAX_FOLDERS) this.folders.delete(this.folders.keys().next().value!);
      this.folders.set(folder, { entries, at: Date.now() });
      this.onChange();
    };
    // A folder that cannot be read has nothing to suggest.
    api.sftp_list(sid, folder.length > 1 ? folder.replace(/\/$/u, "") : folder).then(
      (listing) => done(listing.entries),
      () => done([]),
    );
  }
}
