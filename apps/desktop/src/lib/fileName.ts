export function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

/** Drops the characters a file system refuses. It adds no extension. */
export function safeFileName(title: string, fallback: string): string {
  const base = title
    .replace(/[\\/:*?"<>|\u0000-\u001f]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^\.+/, "")
    .slice(0, 80)
    .replace(/[. ]+$/, "");
  return base || fallback;
}

const two = (n: number) => String(n).padStart(2, "0");

/** The local date, such as `2026-12-18`. */
export function dateStamp(d: Date): string {
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

/** The local time without a colon, which Windows refuses in a file name, such as `1805`. */
export function timeStamp(d: Date): string {
  return `${two(d.getHours())}${two(d.getMinutes())}`;
}
