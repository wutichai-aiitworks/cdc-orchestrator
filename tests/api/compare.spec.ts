import { expect, test } from "@playwright/test";
import {
  API,
  DEMO_UNREACHABLE,
  RUN_PREFIX,
  compareConnection,
  db,
  demoSourceReachable,
  dropSchema,
  expectError,
  expectStatus,
  json,
} from "./helpers";

test.describe.configure({ mode: "serial" });

const created = new Set<string>();
let demo = false;
const scratchSchema = `${RUN_PREFIX.replace(/-/g, "_")}_ddl`;

test.beforeAll(async ({ request }) => {
  demo = await demoSourceReachable(request);
});

test.afterAll(async ({ request }) => {
  for (const id of created) await request.delete(`${API}/compare/profiles/${id}`).catch(() => undefined);
  if (demo) {
    await dropSchema(request, db.targetPort, scratchSchema);
  }
});

test.describe("compare — saved profiles CRUD", () => {
  let id = "";

  test("POST /compare/profiles creates", async ({ request }) => {
    const res = await request.post(`${API}/compare/profiles`, {
      data: {
        name: `${RUN_PREFIX}-cmp`,
        source: compareConnection(db.sourcePort),
        target: compareConnection(db.targetPort),
      },
    });
    await expectStatus(res, 200);
    const body = await json(res);
    id = body.id;
    created.add(id);
    expect(body.name).toBe(`${RUN_PREFIX}-cmp`);
  });

  test("GET /compare/profiles lists it, GET /:id returns it", async ({ request }) => {
    const list = await json(await request.get(`${API}/compare/profiles`));
    expect(list.profiles.some((p: any) => p.id === id)).toBe(true);
    await expectStatus(await request.get(`${API}/compare/profiles/${id}`), 200);
  });

  test("compare profiles never return stored passwords (get and list)", async ({ request }) => {
    const body = await json(await request.get(`${API}/compare/profiles/${id}`));
    expect(body.source.password).toBe("********");
    expect(body.target.password).toBe("********");
    const list = await json(await request.get(`${API}/compare/profiles`));
    const mine = list.profiles.find((p: any) => p.id === id);
    expect(mine.source.password).toBe("********");
  });

  test("******** works for the same login and is refused for another host", async ({ request }) => {
    // Same login: the stored password is used (schema counts reach the database).
    const same = await request.post(`${API}/compare/schema/counts`, {
      data: { connection: { ...compareConnection(db.sourcePort), password: "********" }, schema: db.schema },
    });
    expect([200, 502]).toContain(same.status()); // 502 only when the demo DB is unreachable
    // Another host must never receive the stored password.
    const other = await request.post(`${API}/compare/schema/counts`, {
      data: { connection: { ...compareConnection(db.sourcePort), host: "pw-other.invalid", password: "********" }, schema: db.schema },
    });
    expect(other.status()).toBe(400);
    expect((await json(other)).error ?? "").toContain("enter the connection password again");
  });

  test("PUT /compare/profiles/:id renames", async ({ request }) => {
    const res = await request.put(`${API}/compare/profiles/${id}`, {
      data: {
        name: `${RUN_PREFIX}-cmp-renamed`,
        source: compareConnection(db.sourcePort),
        target: compareConnection(db.targetPort),
      },
    });
    await expectStatus(res, 200);
    expect((await json(res)).name).toBe(`${RUN_PREFIX}-cmp-renamed`);
  });

  test("DELETE /compare/profiles/:id then 404", async ({ request }) => {
    await expectStatus(await request.delete(`${API}/compare/profiles/${id}`), 200);
    created.delete(id);
    await expectStatus(await request.get(`${API}/compare/profiles/${id}`), 404);
  });
});

test.describe("compare — counts, preview, DDL", () => {
  test.beforeEach(() => test.skip(!demo, DEMO_UNREACHABLE));

  test("POST /compare/table/count returns exact count", async ({ request }) => {
    const res = await request.post(`${API}/compare/table/count`, {
      data: { connection: compareConnection(db.sourcePort), schema: db.schema, table: db.smallTable },
    });
    await expectStatus(res, 200);
    const body = await json(res);
    expect(body).toMatchObject({ schema: db.schema, table: db.smallTable });
    expect(body.count).toBeGreaterThan(0);
  });

  test("POST /compare/table/count on a missing table → 400", async ({ request }) => {
    const res = await request.post(`${API}/compare/table/count`, {
      data: { connection: compareConnection(db.sourcePort), schema: db.schema, table: "pw_no_such_table" },
    });
    await expectError(res, 400, /does not exist/);
  });

  test("table names are quoted identifiers (no SQL injection)", async ({ request }) => {
    const res = await request.post(`${API}/compare/table/count`, {
      data: {
        connection: compareConnection(db.sourcePort),
        schema: db.schema,
        table: `${db.smallTable}; DROP TABLE pw_x`,
      },
    });
    await expectError(res, 400, /does not exist/);
  });

  test("POST /compare/table/preview pages rows", async ({ request }) => {
    const res = await request.post(`${API}/compare/table/preview`, {
      data: { connection: compareConnection(db.sourcePort), schema: db.schema, table: db.smallTable, page_size: 2 },
    });
    await expectStatus(res, 200);
    const body = await json(res);
    expect(body.columns.length).toBeGreaterThan(0);
    expect(body.rows.length).toBe(2);
    expect(body.rows[0].length).toBe(body.columns.length);
    expect(body).toMatchObject({ page: 0, page_size: 2, has_more: true });
  });

  test("POST /compare/schema/counts covers the small table", async ({ request }) => {
    const res = await request.post(`${API}/compare/schema/counts`, {
      data: { connection: compareConnection(db.sourcePort), schema: db.schema },
    });
    await expectStatus(res, 200);
    const body = await json(res);
    expect(body.schema).toBe(db.schema);
    expect(body.counts[db.smallTable]).toBeGreaterThan(0);
  });

  test("POST /compare/target/exec-ddl creates and drops a scratch schema", async ({ request }) => {
    const target = compareConnection(db.targetPort);
    await expectStatus(
      await request.post(`${API}/compare/target/exec-ddl`, {
        data: { target, statement: `CREATE SCHEMA IF NOT EXISTS "${scratchSchema}"` },
      }),
      200
    );
    const catalog = await json(
      await request.post(`${API}/profiles/catalog/target`, {
        data: { target_type: "postgres", connection: { ...target, type: undefined } },
      })
    );
    expect(catalog.schemas.map((s: any) => s.name ?? s)).toContain(scratchSchema);

    // DROP needs an explicit allow_drop (B-11); without it nothing is dropped.
    await expectError(
      await request.post(`${API}/compare/target/exec-ddl`, {
        data: { target, statement: `DROP SCHEMA "${scratchSchema}"` },
      }),
      400,
      /allow_drop/
    );
    await expectStatus(
      await request.post(`${API}/compare/target/exec-ddl`, {
        data: { target, statement: `DROP SCHEMA "${scratchSchema}"`, allow_drop: true },
      }),
      200
    );
  });

  test("POST /compare/target/exec-ddl does not chain a second statement (B-11)", async ({ request }) => {
    test.skip(!demo, DEMO_UNREACHABLE);
    const target = compareConnection(db.targetPort);
    const second = `${scratchSchema}_chained`;
    await expectError(
      await request.post(`${API}/compare/target/exec-ddl`, {
        data: { target, statement: `CREATE SCHEMA "${scratchSchema}"; CREATE SCHEMA "${second}"` },
      }),
      400,
      /one statement/
    );
    const catalog = await json(
      await request.post(`${API}/profiles/catalog/target`, {
        data: { target_type: "postgres", connection: { ...target, type: undefined } },
      })
    );
    const names = catalog.schemas.map((s: any) => s.name ?? s);
    expect(names).not.toContain(scratchSchema);
    expect(names).not.toContain(second);
  });

  // B-11: exec-ddl is not a SQL runner. These are refused before any connection is opened,
  // so they point at a closed port and still expect the guard's 400.
  for (const [label, statement] of [
    ["SELECT", "SELECT pg_drop_replication_slot('x')"],
    ["DML", "DELETE FROM bookings.flights"],
    ["GRANT", "GRANT ALL ON SCHEMA public TO PUBLIC"],
    ["COPY TO PROGRAM", "COPY bookings.flights TO PROGRAM 'id'"],
    ["CREATE ROLE", "CREATE ROLE pw_b11 SUPERUSER"],
    ["DROP DATABASE", "DROP DATABASE demo"],
    ["DO block", "DO $$ BEGIN PERFORM 1; END $$"],
    ["CREATE TABLE AS SELECT", "CREATE TABLE t AS SELECT * FROM pg_shadow"],
    ["chained statement", "CREATE SCHEMA a; DROP SCHEMA b"],
    ["comment", "CREATE SCHEMA a -- x"],
  ]) {
    test(`POST /compare/target/exec-ddl rejects ${label} before connecting (B-11)`, async ({ request }) => {
      const res = await request.post(`${API}/compare/target/exec-ddl`, {
        data: { target: compareConnection("9"), statement, allow_drop: true },
      });
      await expectError(res, 400, /statement rejected/);
    });
  }

  test("POST /compare/target/exec-ddl rejects an empty statement", async ({ request }) => {
    const res = await request.post(`${API}/compare/target/exec-ddl`, {
      data: { target: compareConnection(db.targetPort), statement: "   " },
    });
    await expectError(res, 400, /statement is required/);
  });
});
