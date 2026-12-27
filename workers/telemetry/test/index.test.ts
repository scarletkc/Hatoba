import { applyD1Migrations } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { beforeEach, describe, expect, it } from "vitest";
import { count, MAX_COUNTS_LENGTH, MAX_REPORTS_PER_DAY } from "../src/count";
import * as entry from "../src/index";
import { counters } from "../src/report";
import values from "../src/values.json";

const REPORT = {
  version: "0.9.4",
  os: "windows",
  distribution: null,
  os_version: "11",
  arch: "x86_64",
  install: "nsis",
  language: "zh-CN",
  system_language: "zh-Hans",
  in_use_for: "under_a_month",
  first_this_week: true,
  first_this_month: false,
  last_day_used: { features: ["ssh", "ai"], ai_providers: ["openai"], servers: ["ubuntu"] },
};

const today = () => new Date().toISOString().slice(0, 10);

let sender = 0;
beforeEach(async () => {
  await applyD1Migrations(env.DB, env.TEST_MIGRATIONS);
  await env.DB.prepare("DELETE FROM days").run();
  sender += 1;
});

async function send(body: unknown, { path = "/v1/report", method = "POST" } = {}): Promise<number> {
  const request = new Request<unknown, IncomingRequestCfProperties>(`https://telemetry.example${path}`, {
    method,
    headers: { "CF-Connecting-IP": `192.0.2.${sender}` },
    body: method === "GET" ? undefined : typeof body === "string" ? body : JSON.stringify(body),
  });
  return (await entry.default.fetch(request, env)).status;
}

async function days() {
  const { results } = await env.DB.prepare("SELECT day, reports, counts FROM days").all<Record<string, string>>();
  return results.map((row) => ({ ...row, counts: JSON.parse(row.counts ?? "") }));
}

describe("a report", () => {
  // The Workers runtime refuses to start on any other export, which the test runner doesn't.
  it("exports only its handler", () => {
    expect(Object.keys(entry)).toEqual(["default"]);
  });

  it("raises each value it names by one", async () => {
    expect(await send(REPORT)).toBe(204);
    expect(await send({ ...REPORT, os: "macos", os_version: "26", first_this_week: false, last_day_used: null })).toBe(
      204,
    );
    expect(await days()).toEqual([
      {
        day: today(),
        reports: 2,
        counts: {
          "version/0.9.4 windows": 1,
          "version/0.9.4 macos": 1,
          "os/windows 11": 1,
          "os/macos 26": 1,
          "arch/x86_64": 2,
          "install/nsis": 2,
          "language/zh-CN": 2,
          "in_use_for/under_a_month": 2,
          "system_language/zh-Hans": 2,
          first_this_week: 1,
          last_day_used: 1,
          "feature/ssh": 1,
          "feature/ai": 1,
          "ai_provider/openai": 1,
          "server/ubuntu": 1,
        },
      },
    ]);
  });

  it("writes one row, also with every value in it", async () => {
    const { features, ai_providers, servers } = values;
    const keys = counters({ ...REPORT, first_this_month: true, last_day_used: { features, ai_providers, servers } });
    expect(keys).toHaveLength(10 + features.length + ai_providers.length + servers.length);
    expect((await count(env.DB, keys!, today())).meta.rows_written).toBe(1);
    expect((await count(env.DB, keys!, today())).meta.rows_written).toBe(1);
  });

  it("keeps out what isn't on the list", async () => {
    const odd = {
      ...REPORT,
      arch: "prod-db.example.com",
      system_language: "my name",
      last_day_used: { features: ["ssh", "root@10.0.0.1"], ai_providers: "openai", servers: [{ a: 1 }] },
      host: "prod-db.example.com",
    };
    expect(await send(odd)).toBe(204);
    expect(Object.keys((await days())[0]?.counts)).toEqual([
      "version/0.9.4 windows",
      "os/windows 11",
      "install/nsis",
      "language/zh-CN",
      "in_use_for/under_a_month",
      "first_this_week",
      "last_day_used",
      "feature/ssh",
    ]);
  });

  it("names a Linux system by its distribution", () => {
    const linux = (distribution: unknown, os_version: unknown) =>
      counters({ ...REPORT, os: "linux", distribution, os_version })?.filter((key) => key.startsWith("os/"));
    expect(linux("ubuntu", "24.04")).toEqual(["os/linux ubuntu 24.04"]);
    expect(linux("arch", null)).toEqual(["os/linux arch"]);
    expect(linux("other", null)).toEqual(["os/linux other"]);
    expect(linux("homemade", "7")).toEqual([]);
    expect(linux(null, "6.12")).toEqual([]);
    expect(counters({ ...REPORT, distribution: "ubuntu" })).toContain("os/windows 11");
  });

  it("is refused when it isn't one", async () => {
    for (const body of ["", "{", "null", "[]", {}, { ...REPORT, version: "1.0" }, { ...REPORT, os: "plan9" }])
      expect(await send(body)).toBe(400);
    expect(await send({ ...REPORT, padding: "é".repeat(2100) })).toBe(400);
    expect(await send(REPORT, { path: "/" })).toBe(404);
    expect(await send(REPORT, { method: "GET" })).toBe(405);
    expect(await days()).toEqual([]);
  });
});

it("tells whoever opens the address what it is for", async () => {
  const answer = await entry.default.fetch(new Request("https://telemetry.example/"), env);
  expect(answer.status).toBe(302);
  expect(answer.headers.get("Location")).toMatch(/PRIVACY\.md#usage-statistics$/);
  expect(await days()).toEqual([]);
});

describe("a flood", () => {
  it("writes nothing more once the day has its reports", async () => {
    await env.DB.prepare("INSERT INTO days VALUES (?, ?, '{}')").bind(today(), MAX_REPORTS_PER_DAY).run();
    expect((await count(env.DB, ["first_this_week"], today())).meta.rows_written).toBe(0);
    expect(await send(REPORT)).toBe(204);
    expect(await days()).toEqual([{ day: today(), reports: MAX_REPORTS_PER_DAY, counts: {} }]);
  });

  it("can't grow the row with made-up versions without end", async () => {
    const counts = JSON.stringify({ padding: "x".repeat(MAX_COUNTS_LENGTH) });
    await env.DB.prepare("INSERT INTO days VALUES (?, 1, ?)").bind(today(), counts).run();
    expect((await count(env.DB, ["version/9.9.9 linux"], today())).meta.rows_written).toBe(0);
  });

  it("from one address is limited", async () => {
    const statuses: number[] = [];
    for (let i = 0; i < 21; i++) statuses.push(await send(REPORT));
    expect(statuses.slice(0, 20)).toEqual(Array(20).fill(204));
    expect(statuses[20]).toBe(429);
  });
});
