/** Room left in D1's free plan, 100,000 rows written per day, which the whole account shares. */
export const MAX_REPORTS_PER_DAY = 50_000;
/** Made-up version numbers are the only counters a stranger can add. */
export const MAX_COUNTS_LENGTH = 100_000;

const COLUMN = "days.counts";

/** Writes one row, or none once the day is full. */
export async function count(db: D1Database, keys: string[], day: string): Promise<D1Result> {
  const paths = keys.map((key) => `$.${JSON.stringify(key)}`);
  const added = paths.map((_, i) => `?${i + 3}, coalesce(json_extract(${COLUMN}, ?${i + 3}), 0) + 1`);
  return db
    .prepare(
      `INSERT INTO days (day, reports, counts) VALUES (?1, 1, ?2)
       ON CONFLICT (day) DO UPDATE SET reports = reports + 1, counts = json_set(${COLUMN}, ${added.join(", ")})
       WHERE reports < ${MAX_REPORTS_PER_DAY} AND length(${COLUMN}) < ${MAX_COUNTS_LENGTH}`,
    )
    .bind(day, JSON.stringify(Object.fromEntries(keys.map((key) => [key, 1]))), ...paths)
    .run();
}
