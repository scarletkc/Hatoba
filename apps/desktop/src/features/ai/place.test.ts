import { describe, expect, it } from "vitest";
import type { TabSource } from "@/app/tabs";
import { translate, type MessageKey, type Params } from "@/i18n";
import type { HostView, QuickTarget, SerialHostView, TelnetHostView } from "@/ipc/types";
import { connectionFor, conversationPlace, movedFrom, moves, placeLabel, placeName } from "@/lib/ai/place";
import { serverLabel } from "./calls/revertText";

const t = (key: MessageKey, params?: Params) => translate("en", key, params);
const host = (id: string, name: string, address: string, port = 22, username = "root") =>
  ({ id, name, address, port, username, auth_kind: "agent" }) as HostView;
const telnetHost = { id: "t-sw", name: "core-sw", address: "10.0.0.2", port: 23, username: "admin" } as TelnetHostView;
const hosts = [
  host("h-prod", "prod-db", "10.0.0.5"),
  host("h-web", "web-1", "10.0.0.9"),
  host("h-v6", "v6", "2001:db8::1", 2222),
  host("h-nas", "nas", "NAS.local"),
  host("h-web-2", "web-1", "10.0.0.10"),
];

const target = (address: string, port = 22, username = "root"): QuickTarget => ({ address, port, username });
const onHost = (host_id: string) => ({ host_id, quick_target: null });
/** As Rust records it: the address in lowercase and without brackets. */
const onTarget = (quick_target: QuickTarget) => ({ host_id: null, quick_target });
const homeChat = { host_id: null, quick_target: null };
const hostTab = (hostId: string): TabSource => ({ hostId, target: null });
const quickTab = (address: string, port = 22, username = "root"): TabSource => ({
  hostId: null,
  target: target(address, port, username),
});

describe("conversationPlace", () => {
  it("names a host, a deleted host, a quick-connect target, or none", () => {
    expect(placeName(t, conversationPlace(onHost("h-prod"), hosts))).toBe("prod-db");
    expect(placeName(t, conversationPlace(onHost("h-gone"), hosts))).toBe("Deleted host");
    expect(placeName(t, conversationPlace(onTarget(target("2001:db8::1", 2222)), hosts))).toBe(
      "root@[2001:db8::1]:2222",
    );
    expect(placeName(t, conversationPlace(homeChat, hosts))).toBe("No host");
  });
});

describe("movedFrom", () => {
  it("names the host a conversation moves off, empty when it was deleted", () => {
    expect(movedFrom(onHost("h-prod"), hostTab("h-web"), hosts)).toEqual({ from: "prod-db", to: "web-1" });
    expect(movedFrom(onHost("h-gone"), hostTab("h-web"), hosts)).toEqual({ from: "", to: "web-1" });
    expect(movedFrom(onHost("h-prod"), quickTab("10.0.0.7"), hosts)).toEqual({
      from: "prod-db",
      to: "root@10.0.0.7:22",
    });
    expect(movedFrom(onHost("h-prod"), hostTab("h-prod"), hosts)).toBeNull();
  });

  it("names the server a fork's copies came from when the fork could not tell which it is", () => {
    const fork = (origin: string) => ({ ...homeChat, origin });
    expect(movedFrom(fork("old-name"), hostTab("h-web"), hosts)).toEqual({ from: "old-name", to: "web-1" });
    expect(movedFrom(fork(""), quickTab("10.0.0.7"), hosts)).toEqual({ from: "", to: "root@10.0.0.7:22" });
    expect(movedFrom(fork("web-1"), hostTab("h-web-2"), hosts)).toBeNull();
    expect(movedFrom(homeChat, hostTab("h-web"), hosts)).toBeNull();
  });

  it("names the quick-connect target a conversation moves off", () => {
    const on7 = onTarget(target("10.0.0.7"));
    expect(movedFrom(on7, hostTab("h-prod"), hosts)).toEqual({ from: "root@10.0.0.7:22", to: "prod-db" });
    expect(movedFrom(on7, quickTab("10.0.0.8"), hosts)).toEqual({ from: "root@10.0.0.7:22", to: "root@10.0.0.8:22" });
    expect(movedFrom(on7, quickTab("10.0.0.7", 2222), hosts)).toEqual({
      from: "root@10.0.0.7:22",
      to: "root@10.0.0.7:2222",
    });
    expect(movedFrom(on7, quickTab("10.0.0.7"), hosts)).toBeNull();
    expect(movedFrom(on7, quickTab("DB.Example"), hosts)).toEqual({
      from: "root@10.0.0.7:22",
      to: "root@db.example:22",
    });
  });

  it("stays on a target whose user name has a space", () => {
    const user = "domain user";
    expect(movedFrom(onTarget(target("10.0.0.7", 22, user)), quickTab("10.0.0.7", 22, user), hosts)).toBeNull();
    expect(movedFrom(onTarget(target("10.0.0.7", 22, user)), hostTab("h-prod"), hosts)).toEqual({
      from: "domain user@10.0.0.7:22",
      to: "prod-db",
    });
  });

  it("does not note a move between a target and the host saved from it", () => {
    expect(movedFrom(onTarget(target("10.0.0.9")), hostTab("h-web"), hosts)).toBeNull();
    expect(movedFrom(onHost("h-web"), quickTab("10.0.0.9"), hosts)).toBeNull();
    expect(movedFrom(onTarget(target("2001:db8::1", 2222)), hostTab("h-v6"), hosts)).toBeNull();
    expect(movedFrom(onHost("h-v6"), quickTab("[2001:DB8::1]", 2222), hosts)).toBeNull();
    // Addresses compare in any letter case, as quick connect compares them.
    expect(movedFrom(onTarget(target("nas.local")), hostTab("h-nas"), hosts)).toBeNull();
    expect(movedFrom(onHost("h-nas"), quickTab("nas.local"), hosts)).toBeNull();
    expect(movedFrom(onTarget(target("nas.local")), quickTab("NAS.local"), hosts)).toBeNull();
  });

  it("names nothing where Rust writes no note", () => {
    expect(movedFrom(homeChat, hostTab("h-prod"), hosts)).toBeNull();
    expect(movedFrom(homeChat, quickTab("10.0.0.7"), hosts)).toBeNull();
    expect(movedFrom(onHost("h-prod"), hostTab("h-gone"), hosts)).toBeNull();
    expect(movedFrom(onTarget(target("10.0.0.7")), hostTab("h-gone"), hosts)).toBeNull();
    expect(movedFrom(onHost("h-web"), hostTab("h-web-2"), hosts)).toBeNull();
  });
});

describe("Telnet tabs", () => {
  const all = [...hosts, telnetHost];
  const telnetTab = (hostId: string): TabSource => ({ hostId: null, target: null, telnet: { hostId } });
  const quickTelnet: TabSource = {
    hostId: null,
    target: null,
    telnet: { hostId: null, address: "10.0.0.3", port: 23 },
  };

  it("move a conversation to their saved host, and leave it where it was without one", () => {
    expect(movedFrom(onHost("h-prod"), telnetTab("t-sw"), all)).toEqual({ from: "prod-db", to: "core-sw" });
    expect(moves(onHost("t-sw"), telnetTab("t-sw"))).toBe(false);
    expect(moves(onHost("h-prod"), quickTelnet)).toBe(false);
  });

  it("are what Connect to opens for a conversation on a Telnet host", () => {
    expect(connectionFor(onHost("t-sw"), all)).toEqual({ name: "core-sw", source: telnetTab("t-sw") });
  });
});

describe("Serial tabs", () => {
  const serialHost = { id: "s-con", name: "console", baud_rate: 9600, serial_port: "COM3" } as SerialHostView;
  const all = [...hosts, serialHost];
  const serialTab: TabSource = { hostId: null, target: null, serial: { hostId: "s-con" } };

  it("move a conversation to their saved host, and are what Connect to opens for it", () => {
    expect(movedFrom(onHost("h-prod"), serialTab, all)).toEqual({ from: "prod-db", to: "console" });
    expect(moves(onHost("s-con"), serialTab)).toBe(false);
    expect(connectionFor(onHost("s-con"), all)).toEqual({ name: "console", source: serialTab });
  });
});

describe("connectionFor", () => {
  it("opens the conversation's host", () => {
    expect(connectionFor(onHost("h-prod"), hosts)).toEqual({ name: "prod-db", source: hostTab("h-prod") });
    expect(connectionFor(onHost("h-gone"), hosts)).toBeNull();
    expect(connectionFor(homeChat, hosts)).toBeNull();
  });

  it("opens its quick-connect target, as the host saved from it when there is one", () => {
    expect(connectionFor(onTarget(target("10.0.0.7", 2222)), hosts)).toEqual({
      name: "root@10.0.0.7:2222",
      source: quickTab("10.0.0.7", 2222),
    });
    expect(connectionFor(onTarget(target("10.0.0.7", 22, "domain user")), hosts)).toEqual({
      name: "domain user@10.0.0.7:22",
      source: quickTab("10.0.0.7", 22, "domain user"),
    });
    expect(connectionFor(onTarget(target("10.0.0.9")), hosts)).toEqual({ name: "web-1", source: hostTab("h-web") });
    expect(connectionFor(onTarget(target("2001:db8::1", 2222)), hosts)).toEqual({
      name: "v6",
      source: hostTab("h-v6"),
    });
  });
});

describe("local terminal tabs", () => {
  const onLocal = (local: string) => ({ host_id: null, quick_target: null, local });
  const localTab: TabSource = {
    hostId: null,
    target: null,
    local: { id: "pwsh", name: "PowerShell", kind: "powershell" },
  };

  it("records the computer, and names this one This Computer", () => {
    expect(placeName(t, conversationPlace(onLocal("DEMO-PC"), hosts), "DEMO-PC")).toBe("This Computer");
    expect(placeName(t, conversationPlace(onLocal("LAPTOP"), hosts), "DEMO-PC")).toBe("Local terminal on LAPTOP");
    expect(placeLabel(t, "DEMO-PC (local terminal)", "DEMO-PC")).toBe("This Computer");
    expect(placeLabel(t, "prod-db", "DEMO-PC")).toBe("prod-db");
  });

  it("moves a conversation to this computer, named as Rust's notes name it", () => {
    expect(moves(onLocal("DEMO-PC"), localTab, "DEMO-PC")).toBe(false);
    expect(moves(onLocal("LAPTOP"), localTab, "DEMO-PC")).toBe(true);
    expect(movedFrom(onHost("h-prod"), localTab, hosts, "DEMO-PC")).toEqual({
      from: "prod-db",
      to: "DEMO-PC (local terminal)",
    });
    expect(movedFrom(onLocal("DEMO-PC"), hostTab("h-web"), hosts, "DEMO-PC")).toEqual({
      from: "DEMO-PC (local terminal)",
      to: "web-1",
    });
    expect(movedFrom(homeChat, localTab, hosts, "DEMO-PC")).toBeNull();
  });

  it("opens a local terminal for a conversation that was on this computer's", () => {
    expect(connectionFor(onLocal("DEMO-PC"), hosts, "DEMO-PC")).toEqual({
      name: "DEMO-PC (local terminal)",
      source: "local",
    });
    expect(connectionFor(onLocal("LAPTOP"), hosts, "DEMO-PC")).toBeNull();
  });

  it("names the server of a local tab's file changes This Computer", () => {
    expect(serverLabel(t, "local")).toBe("This Computer");
    expect(serverLabel(t, "wsl:Ubuntu")).toBe("This Computer · Ubuntu");
    expect(serverLabel(t, "root@web-1:22")).toBe("root@web-1:22");
  });
});
