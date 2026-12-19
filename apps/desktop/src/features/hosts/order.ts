import type { HostView, SerialHostView } from "@/ipc/types";
import type { ListSort } from "./ui";

/** A serial host has a port on this device where the others have an address. */
export type HostLike = Pick<HostView, "name" | "tags" | "favorite" | "group_id" | "last_connected_at" | "sort"> &
  Partial<Pick<HostView, "address" | "port" | "username"> & Pick<SerialHostView, "serial_port">>;

export const addressOf = (host: HostLike) => host.address ?? host.serial_port ?? "";

export interface HostFilter {
  group: string | null;
  favorites: boolean;
  tags: string[];
}

export function applyFilter<T extends HostLike>(hosts: T[], filter: HostFilter): T[] {
  return hosts.filter(
    (h) =>
      (filter.group === null || h.group_id === filter.group) &&
      (!filter.favorites || h.favorite) &&
      filter.tags.every((tag) => h.tags.includes(tag)),
  );
}

export function sortHosts<T extends HostLike>(hosts: T[], sort: ListSort, locale: string): T[] {
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: "base" });
  const byName = (a: T, b: T) => collator.compare(a.name, b.name);
  const out = [...hosts];
  switch (sort) {
    case "recent":
      return out.sort((a, b) => (b.last_connected_at ?? -1) - (a.last_connected_at ?? -1) || byName(a, b));
    case "name":
      return out.sort(byName);
    case "address":
      return out.sort((a, b) => collator.compare(addressOf(a), addressOf(b)) || byName(a, b));
    case "custom": {
      const place = (h: T) => (h.sort > 0 ? h.sort : Infinity);
      return out.sort((a, b) => place(a) - place(b) || byName(a, b));
    }
  }
}

/**
 * `pending`, a custom order just made, stands in for the hosts' places until they reload with the new
 * ones.
 */
export function orderHosts<T extends HostLike & Pick<HostView, "id">>(
  hosts: T[],
  sort: ListSort,
  locale: string,
  pending: string[] | null,
): T[] {
  const sorted = sortHosts(hosts, sort, locale);
  if (sort !== "custom" || !pending) return sorted;
  const at = new Map(pending.map((id, i) => [id, i]));
  const index = (h: T) => at.get(h.id) ?? pending.length;
  return sorted.sort((a, b) => index(a) - index(b));
}

export function moveHosts(order: string[], shown: string[], moving: string[], before: string | null): string[] {
  const moved = new Set(moving);
  const rest = order.filter((id) => !moved.has(id));
  let at: number;
  if (before !== null && !moved.has(before)) {
    at = rest.indexOf(before);
  } else {
    const staying = shown.filter((id) => !moved.has(id));
    if (staying.length === 0) return order;
    at = rest.indexOf(staying[staying.length - 1]) + 1;
  }
  if (at < 0) return order;
  return [...rest.slice(0, at), ...order.filter((id) => moved.has(id)), ...rest.slice(at)];
}
