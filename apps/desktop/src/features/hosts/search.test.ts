import { describe, expect, it } from "vitest";
import type { HostLike } from "./order";
import { buildHostIndex, searchHosts } from "./search";

const host = (name: string, address: string): HostLike => ({
  name,
  address,
  port: 22,
  username: "deploy",
  tags: [],
  favorite: false,
  group_id: null,
  last_connected_at: null,
  sort: 0,
});

describe("a search for a target", () => {
  const index = buildHostIndex([host("web", "10.0.0.5"), host("lab", "fe80::1"), host("attic", "fe80::2")]);
  const find = (query: string) => searchHosts(index, query).map((h) => h.name);

  it.each([
    "fe80::1",
    "fe80::1:22",
    "deploy@fe80::1:22",
    "[fe80::1]",
    "[fe80::1",
    "[fe80::1]:22",
    "deploy@[FE80::1]:22",
  ])("finds an IPv6 host by %s", (query) => expect(find(query)).toEqual(["lab"]));

  it("finds other hosts by user, address and port", () => {
    expect(find("deploy@10.")).toEqual(["web"]);
    expect(find("0.5:22")).toEqual(["web"]);
  });
});
