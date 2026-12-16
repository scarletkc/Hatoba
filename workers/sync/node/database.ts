import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync, type SQLInputValue, type StatementSync } from "node:sqlite";

/** The part of a D1 result that the Worker reads. */
export interface SqliteResult<T = Record<string, unknown>> {
  success: true;
  results: T[];
  meta: { changes: number };
}

/** wrangler's table, so a database keeps the same record of applied migrations as on D1. */
const MIGRATIONS_TABLE = `CREATE TABLE IF NOT EXISTS d1_migrations(
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT UNIQUE,
  applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL
)`;

function toSqlValue(value: unknown): SQLInputValue {
  if (typeof value === "boolean") return value ? 1 : 0;
  if (
    value === null ||
    typeof value === "string" ||
    typeof value === "number" ||
    typeof value === "bigint" ||
    value instanceof Uint8Array
  ) {
    return value;
  }
  // D1 refuses these too. The value itself is never echoed: it may be a secret.
  throw new TypeError(`Cannot bind a value of type ${typeof value}`);
}

export class SqliteStatement {
  constructor(
    private readonly db: SqliteD1,
    readonly sql: string,
    readonly params: readonly SQLInputValue[] = [],
  ) {}

  /** Returns a new statement, as D1 does, so one prepared statement can be bound many times. */
  bind(...values: unknown[]): SqliteStatement {
    return new SqliteStatement(this.db, this.sql, values.map(toSqlValue));
  }

  async first<T = Record<string, unknown>>(column?: string): Promise<T | null> {
    const row = this.db.execute(this).results[0];
    if (row === undefined) return null;
    return (column === undefined ? row : row[column]) as T;
  }

  async all<T = Record<string, unknown>>(): Promise<SqliteResult<T>> {
    return this.db.execute<T>(this);
  }

  async run<T = Record<string, unknown>>(): Promise<SqliteResult<T>> {
    return this.db.execute<T>(this);
  }
}

/**
 * The subset of the D1 binding that the Worker uses, on SQLite in this process.
 *
 * `node:sqlite` is synchronous, so a statement or a batch runs to its end before any other
 * request's code does: a batch is as isolated as D1's, and each statement as atomic.
 */
export class SqliteD1 {
  private readonly db: DatabaseSync;
  private readonly statements = new Map<string, StatementSync>();
  private readonly totalChanges: StatementSync;

  constructor(path: string) {
    this.db = new DatabaseSync(path);
    this.db.exec("PRAGMA journal_mode = WAL");
    this.totalChanges = this.db.prepare("SELECT total_changes() AS n");
  }

  prepare(sql: string): SqliteStatement {
    return new SqliteStatement(this, sql);
  }

  /** One transaction, like D1's batch: a failing statement rolls back the whole batch. */
  async batch<T = Record<string, unknown>>(statements: SqliteStatement[]): Promise<SqliteResult<T>[]> {
    return this.transaction(() => statements.map((statement) => this.execute<T>(statement)));
  }

  execute<T = Record<string, unknown>>(statement: SqliteStatement): SqliteResult<T> {
    let prepared = this.statements.get(statement.sql);
    if (!prepared) {
      prepared = this.db.prepare(statement.sql);
      this.statements.set(statement.sql, prepared);
    }
    const before = this.changeCount();
    const results = prepared.all(...statement.params) as T[];
    return { success: true, results, meta: { changes: this.changeCount() - before } };
  }

  /** Applies the `.sql` files in `dir` that are not applied yet, in file-name order, as wrangler does. */
  migrate(dir: string): string[] {
    this.db.exec(MIGRATIONS_TABLE);
    const applied = new Set(
      this.db
        .prepare("SELECT name FROM d1_migrations")
        .all()
        .map((row) => String(row.name)),
    );
    const pending = readdirSync(dir)
      .filter((name) => name.endsWith(".sql") && !applied.has(name))
      .sort();
    for (const name of pending) {
      const sql = readFileSync(join(dir, name), "utf8");
      this.transaction(() => {
        this.db.exec(sql);
        this.db.prepare("INSERT INTO d1_migrations (name) VALUES (?)").run(name);
      });
    }
    return pending;
  }

  close(): void {
    this.db.close();
  }

  private changeCount(): number {
    return Number((this.totalChanges.get() as { n: number }).n);
  }

  private transaction<R>(work: () => R): R {
    this.db.exec("BEGIN IMMEDIATE");
    try {
      const result = work();
      this.db.exec("COMMIT");
      return result;
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
  }
}
