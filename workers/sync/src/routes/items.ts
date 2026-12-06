import { Hono } from "hono";
import {
  DEFAULT_PULL_LIMIT,
  MAX_BODY_BYTES_PUSH,
  MAX_CHANGES_PER_PUSH,
  MAX_ENVELOPE_BYTES,
  MAX_PULL_LIMIT,
} from "../config";
import type { AppEnv } from "../env";
import { ApiError } from "../errors";
import { limitBody, requireSession } from "../middleware";
import { exceedsBytes } from "../util";
import { invalid, isObject, readBoolean, readId, readInteger, readJsonBody, type JsonObject } from "../validate";

export const itemsRoutes = new Hono<AppEnv>();

interface ItemRow {
  id: string;
  envelope: string | null;
  revision: number;
  seq: number;
  deleted: number;
  updated_at: number;
}

interface ServerItem {
  revision: number;
  seq: number;
  deleted: boolean;
  envelope: string | null;
  updated_at: number;
}

type PushResult =
  | { id: string; status: "ok"; revision: number; seq: number }
  | { id: string; status: "conflict"; server: ServerItem }
  | { id: string; status: "error"; error: "too_large" | "not_found" };

interface Change {
  id: string;
  baseRevision: number;
  deleted: boolean;
  envelope: string | null;
  updatedAt: number | null;
}

const ITEM_COLUMNS = "id, envelope, revision, seq, deleted, updated_at";

/** Stay under D1's 100 bound parameters per statement limit for conflict lookups. */
const MAX_IN_PARAMS = 90;

const toServerItem = (row: ItemRow): ServerItem => ({
  revision: row.revision,
  seq: row.seq,
  deleted: row.deleted === 1,
  envelope: row.envelope,
  updated_at: row.updated_at,
});

function readQueryInteger(raw: string | undefined, name: string, fallback: number, min: number): number {
  if (raw === undefined) return fallback;
  if (!/^\d{1,15}$/.test(raw)) throw invalid(name, "must be a non-negative integer");
  const value = Number(raw);
  if (value < min) throw invalid(name, `must be at least ${min}`);
  return value;
}

/**
 * Incremental pull: items with `seq > since`, ordered by `seq`. One extra row is fetched to
 * learn whether more pages exist; `limit` above the maximum is clamped.
 */
itemsRoutes.get("/items", requireSession(), async (c) => {
  const since = readQueryInteger(c.req.query("since"), "since", 0, 0);
  const limit = Math.min(readQueryInteger(c.req.query("limit"), "limit", DEFAULT_PULL_LIMIT, 1), MAX_PULL_LIMIT);

  const { results } = await c.env.DB.prepare(
    `SELECT ${ITEM_COLUMNS} FROM items WHERE seq > ? ORDER BY seq LIMIT ?`,
  )
    .bind(since, limit + 1)
    .all<ItemRow>();

  const hasMore = results.length > limit;
  const page = hasMore ? results.slice(0, limit) : results;
  return c.json({
    items: page.map((row) => ({ id: row.id, ...toServerItem(row) })),
    next_since: page.at(-1)?.seq ?? since,
    has_more: hasMore,
  });
});

function parseChange(raw: unknown): Change {
  if (!isObject(raw)) throw invalid("change", "must be an object");
  const deleted = readBoolean(raw, "deleted");
  const envelope = raw.envelope ?? null;
  if (deleted) {
    if (envelope !== null) throw invalid("envelope", "must be null for deleted items");
  } else if (typeof envelope !== "string" || envelope.length === 0) {
    throw invalid("envelope", "must be a non-empty string unless the item is deleted");
  }
  return {
    id: readId(raw, "id"),
    baseRevision: readInteger(raw, "base_revision", { min: 0 }),
    deleted,
    envelope,
    updatedAt: raw.updated_at === undefined || raw.updated_at === null ? null : readInteger(raw, "updated_at", { min: 0 }),
  };
}

/**
 * Validates the whole request before anything is written. Structural problems reject the
 * request (400/413); an oversized envelope is a per-change `too_large` result instead, so one
 * bad item can never block the rest of a client's push queue.
 */
function parseChanges(body: JsonObject): Change[] {
  const raw = body.changes;
  if (!Array.isArray(raw)) throw invalid("changes", "must be an array");
  if (raw.length > MAX_CHANGES_PER_PUSH) {
    throw new ApiError(413, "too_many_changes", `At most ${MAX_CHANGES_PER_PUSH} changes per request`);
  }
  const seen = new Set<string>();
  return raw.map((entry, index) => {
    try {
      const change = parseChange(entry);
      if (seen.has(change.id)) throw invalid("id", "appears more than once in the request");
      seen.add(change.id);
      return change;
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) throw invalid(`changes[${index}]`, err.message);
      throw err;
    }
  });
}

/**
 * Applies all valid changes in one D1 batch (a single transaction): reserve `count` sequence
 * numbers up front on `meta.seq`, then run each insert (`base_revision = 0`) or compare-and-swap
 * update (`revision = base_revision`) in request order with its assigned seq. RETURNING yields the
 * new revision and seq; no row means the optimistic check lost. A lost race still consumes its seq
 * slot - gaps are allowed, only monotonicity matters. Any misses are fetched together in one batch
 * to distinguish `conflict` from `not_found`.
 *
 * The reservation starts from the larger of `meta.seq` and the highest item `seq`: a client in D1
 * direct mode writes items in single statements and catches `meta.seq` up only afterwards, so
 * `meta.seq` alone could hand out a seq that an item already has, and a client whose pull cursor
 * is past it would never see this change. D1 direct mode allocates the same way.
 */
async function applyChanges(
  db: D1Database,
  entries: { index: number; change: Change }[],
  results: (PushResult | undefined)[],
  now: number,
): Promise<void> {
  const count = entries.length;
  if (count === 0) return;

  const bumpSeq = db
    .prepare("UPDATE meta SET seq = MAX(seq, (SELECT COALESCE(MAX(seq), 0) FROM items)) + ? WHERE id = 1")
    .bind(count);
  const insertStmt = db.prepare(
    `INSERT INTO items (id, envelope, revision, seq, deleted, updated_at)
     VALUES (?, ?, 1, (SELECT seq FROM meta WHERE id = 1) - ?, ?, ?)
     ON CONFLICT(id) DO NOTHING
     RETURNING revision, seq`,
  );
  const updateStmt = db.prepare(
    `UPDATE items
     SET envelope = ?, deleted = ?, revision = revision + 1,
         seq = (SELECT seq FROM meta WHERE id = 1) - ?, updated_at = ?
     WHERE id = ? AND revision = ?
     RETURNING revision, seq`,
  );

  const statements: D1PreparedStatement[] = [bumpSeq];
  for (let k = 0; k < count; k++) {
    const { id, baseRevision, envelope } = entries[k]!.change;
    const deleted = entries[k]!.change.deleted ? 1 : 0;
    const updatedAt = entries[k]!.change.updatedAt ?? now;
    const offset = count - 1 - k;
    statements.push(
      baseRevision === 0
        ? insertStmt.bind(id, envelope, offset, deleted, updatedAt)
        : updateStmt.bind(envelope, deleted, offset, updatedAt, id, baseRevision),
    );
  }

  const batchResults = await db.batch<{ revision: number; seq: number }>(statements);
  const misses: { index: number; change: Change }[] = [];
  for (let k = 0; k < count; k++) {
    const entry = entries[k]!;
    const applied = batchResults[k + 1]?.results[0];
    if (applied) {
      results[entry.index] = {
        id: entry.change.id,
        status: "ok",
        revision: applied.revision,
        seq: applied.seq,
      };
    } else {
      misses.push(entry);
    }
  }

  if (misses.length === 0) return;

  const selects: D1PreparedStatement[] = [];
  for (let i = 0; i < misses.length; i += MAX_IN_PARAMS) {
    const chunk = misses.slice(i, i + MAX_IN_PARAMS);
    const placeholders = chunk.map(() => "?").join(", ");
    selects.push(
      db
        .prepare(`SELECT ${ITEM_COLUMNS} FROM items WHERE id IN (${placeholders})`)
        .bind(...chunk.map((m) => m.change.id)),
    );
  }

  const byId = new Map<string, ItemRow>();
  const selectResults = await db.batch<ItemRow>(selects);
  for (const res of selectResults) {
    for (const row of res.results) byId.set(row.id, row);
  }
  for (const { index, change } of misses) {
    const current = byId.get(change.id);
    // base_revision > 0 for an item the server has never seen (e.g. the database was reset).
    results[index] = current
      ? { id: change.id, status: "conflict", server: toServerItem(current) }
      : { id: change.id, status: "error", error: "not_found" };
  }
}

itemsRoutes.post("/items", requireSession(), limitBody(MAX_BODY_BYTES_PUSH), async (c) => {
  const changes = parseChanges(await readJsonBody(c));
  const now = Date.now();

  const results: (PushResult | undefined)[] = new Array(changes.length);
  const applicable: { index: number; change: Change }[] = [];
  for (let index = 0; index < changes.length; index++) {
    const change = changes[index]!;
    if (change.envelope !== null && exceedsBytes(change.envelope, MAX_ENVELOPE_BYTES)) {
      results[index] = { id: change.id, status: "error", error: "too_large" };
    } else {
      applicable.push({ index, change });
    }
  }

  await applyChanges(c.env.DB, applicable, results, now);
  return c.json({ results });
});
