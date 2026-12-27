-- One row per UTC day, because D1's free plan limits the rows written per day: a report then writes
-- one row, however much it says. `counts` maps a counter such as "os/windows 11" to a number, so
-- which values came in the same report can't be read back.
CREATE TABLE days (
  day     TEXT PRIMARY KEY,   -- YYYY-MM-DD
  reports INTEGER NOT NULL,
  counts  TEXT NOT NULL       -- JSON object
) WITHOUT ROWID;
