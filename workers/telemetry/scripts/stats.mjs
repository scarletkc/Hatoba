// Prints the usage statistics (README.md) of the deployed database after `npx wrangler login`, or
// of the local one of `npm run dev` with --local.
// Usage: npm run stats [-- --days 7] [-- --local]
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const WORKER = fileURLToPath(new URL("..", import.meta.url));
const WRANGLER = fileURLToPath(new URL("../node_modules/wrangler/bin/wrangler.js", import.meta.url));

const { values } = parseArgs({
  options: { days: { type: "string", default: "7" }, local: { type: "boolean", default: false } },
});
const days = Number.parseInt(values.days, 10);
const sql = `SELECT day, reports, counts FROM days WHERE day > date('now', '-${days} days') ORDER BY day`;
const output = execFileSync(
  process.execPath,
  [WRANGLER, "d1", "execute", "DB", values.local ? "--local" : "--remote", "--json", "--command", sql],
  { cwd: WORKER, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
);
const rows = JSON.parse(output)[0].results.map((row) => ({ ...row, counts: JSON.parse(row.counts) }));

const total = {};
for (const { counts } of rows)
  for (const [key, count] of Object.entries(counts)) total[key] = (total[key] ?? 0) + count;
const reports = rows.reduce((sum, row) => sum + row.reports, 0);

console.log(`\nReports per day (UTC), and how many were a device's first of the week or month`);
console.table(
  rows.map(({ day, reports, counts }) => ({
    day,
    reports,
    week: counts.first_this_week ?? 0,
    month: counts.first_this_month ?? 0,
  })),
);

// What was used is in the report after it, so a device's first report has none.
const USED = new Set(["feature", "ai_provider", "server"]);
const tables = Map.groupBy(
  Object.entries(total).filter(([key]) => key.includes("/")),
  ([key]) => key.slice(0, key.indexOf("/")),
);
for (const [name, entries] of tables) {
  const of = USED.has(name) ? total.last_day_used : reports;
  console.log(`\n${name}, share of ${of} ${USED.has(name) ? "days of use" : "reports"}`);
  console.table(
    entries
      .sort(([, a], [, b]) => b - a)
      .map(([key, count]) => ({
        [name]: key.slice(name.length + 1),
        count,
        share: `${((100 * count) / of).toFixed(1)}%`,
      })),
  );
}
