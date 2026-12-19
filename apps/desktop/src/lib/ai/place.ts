import { tabHostId, type TabSource } from "@/app/tabs";
import type { MessageKey, Params } from "@/i18n";
import { isSerialHost, isSshHost, type AiConversationView, type AnyHostView, type QuickTarget } from "@/ipc/types";
import { formatTarget, sameTarget, savedHostFor } from "@/session/quickConnect";

type Tr = (key: MessageKey, params?: Params) => string;
type Recorded = Pick<AiConversationView, "host_id" | "quick_target"> &
  Partial<Pick<AiConversationView, "origin" | "local">>;

/** A stored format: it must match what Rust's `local_name` writes. */
const LOCAL_SUFFIX = " (local terminal)";

export function localName(device: string): string {
  return `${device}${LOCAL_SUFFIX}`;
}

export function placeLabel(t: Tr, name: string, device = ""): string {
  if (!name.endsWith(LOCAL_SUFFIX)) return name;
  const of = name.slice(0, -LOCAL_SUFFIX.length);
  return of === device ? t("terminal.local.thisComputer") : t("ai.place.localOn", { device: of });
}

/**
 * Like Rust's `AiQuickTarget::new`: a target as a conversation records it, the address in
 * lowercase and without brackets.
 */
export function recordedTarget(t: QuickTarget): QuickTarget {
  return { address: t.address.replace(/^\[(.*)\]$/, "$1").toLowerCase(), port: t.port, username: t.username };
}

export type ConversationPlace =
  | { kind: "host"; host: AnyHostView }
  | { kind: "deleted" }
  | { kind: "target"; target: QuickTarget }
  | { kind: "local"; device: string }
  | { kind: "none" };

export function conversationPlace(c: Recorded, hosts: AnyHostView[]): ConversationPlace {
  if (c.host_id) {
    const host = hosts.find((h) => h.id === c.host_id);
    return host ? { kind: "host", host } : { kind: "deleted" };
  }
  if (c.quick_target) return { kind: "target", target: c.quick_target };
  return c.local ? { kind: "local", device: c.local } : { kind: "none" };
}

export function placeName(t: Tr, place: ConversationPlace, device = ""): string {
  switch (place.kind) {
    case "host":
      return place.host.name;
    case "deleted":
      return t("ai.history.hostGone");
    case "target":
      return formatTarget(place.target);
    case "local":
      return placeLabel(t, localName(place.device), device);
    case "none":
      return t("ai.history.noHost");
  }
}

function hostSource(host: AnyHostView): TabSource {
  if (isSshHost(host)) return { hostId: host.id, target: null };
  const source = { hostId: host.id };
  return isSerialHost(host)
    ? { hostId: null, target: null, serial: source }
    : { hostId: null, target: null, telnet: source };
}

export function connectionFor(
  c: Recorded,
  hosts: AnyHostView[],
  device = "",
): { name: string; source: TabSource | "local" } | null {
  const place = conversationPlace(c, hosts);
  if (place.kind === "host") return { name: place.host.name, source: hostSource(place.host) };
  if (place.kind === "local") return place.device === device ? { name: localName(device), source: "local" } : null;
  if (place.kind !== "target") return null;
  const saved = savedHostFor(hosts.filter(isSshHost), place.target);
  return saved
    ? { name: saved.name, source: { hostId: saved.id, target: null } }
    : { name: formatTarget(place.target), source: { hostId: null, target: place.target } };
}

/** As Rust's `open_turn` decides. */
export function moves(c: Recorded, tab: TabSource, device = ""): boolean {
  if (tab.local) return c.host_id !== null || c.quick_target !== null || c.local !== device;
  // A saved Telnet host is a host; a Telnet quick connection is no place, so the conversation
  // stays.
  if (tab.telnet) return tab.telnet.hostId !== null && c.host_id !== tab.telnet.hostId;
  if (tab.serial) return c.host_id !== tab.serial.hostId;
  return tab.hostId !== null
    ? c.host_id !== tab.hostId
    : c.host_id !== null || !c.quick_target || !sameTarget(c.quick_target, tab.target);
}

/**
 * The `host_change` note the next message in `tab` gets, as Rust's `moved_from` and
 * `notes_before` name it: `from`, the conversation's host (empty when it was deleted since) or
 * target, or with neither, a fork's `origin`, and `to`, the tab's. Null when Rust writes none:
 * the message does not move the conversation, it was nowhere (a home tab chat), the move is
 * between a target and the saved host with its address, port, and user (as after Save as
 * Host), the tab's saved host was deleted, or both have one name.
 */
export function movedFrom(
  c: Recorded,
  tab: TabSource,
  hosts: AnyHostView[],
  device = "",
): { from: string; to: string } | null {
  if (!moves(c, tab, device)) return null;
  const old = hosts.find((h) => h.id === c.host_id);
  const nextId = tabHostId(tab);
  const next = hosts.find((h) => h.id === nextId);
  let from: string | null;
  if (c.host_id) from = tab.target && old && isSshHost(old) && sameTarget(old, tab.target) ? null : (old?.name ?? "");
  else if (c.quick_target)
    from = next && isSshHost(next) && sameTarget(next, c.quick_target) ? null : formatTarget(c.quick_target);
  else from = c.local ? localName(c.local) : (c.origin ?? null);
  const to = tab.local
    ? localName(device)
    : nextId !== null
      ? next?.name
      : tab.target
        ? formatTarget(recordedTarget(tab.target))
        : undefined;
  return from !== null && to !== undefined && from !== to ? { from, to } : null;
}
