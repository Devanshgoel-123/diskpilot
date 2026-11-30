// node --test site/tests — anonymous iPhone usage events, with a fake database.
import assert from "node:assert/strict";
import { test } from "node:test";

import handler, { cleanBatch } from "../api/events.js";

const ID = "3f2b8c1e-9a4d-4e7f-8b21-0c5d6e7f8a9b";
const now = Date.UTC(2026, 10, 21, 12, 0, 0);
const at = Math.floor(now / 1000) - 120;

test("keeps known events and small values only", () => {
  const b = cleanBatch(
    {
      installId: ID,
      appVersion: "0.2.0",
      osVersion: "iOS-18.1",
      events: [
        { name: "bin_emptied", props: { items: "12", size: "1-5GB", email: "a@b.com" }, at },
        { name: "steal_photos", props: {}, at },
        { name: "deck", props: { title: "<script>alert(1)</script>" }, at },
        { name: "app_open", props: {}, at: at + 86400 * 2 },
      ],
    },
    now,
  );
  assert.equal(b.events.length, 2);
  // "email" is a valid key shape but its value has an "@", so it is dropped.
  assert.deepEqual(b.events[0].props, { items: "12", size: "1-5GB" });
  assert.deepEqual(b.events[1].props, {}, "markup is not stored");
});

test("rejects batches that are not the app's", () => {
  assert.equal(cleanBatch({ installId: "nope", events: [] }, now), null);
  assert.equal(cleanBatch({ installId: ID }, now), null);
  assert.equal(cleanBatch(null, now), null);
});

function res() {
  const r = { code: 0, headers: {}, body: null };
  r.setHeader = (k, v) => (r.headers[k] = v);
  r.status = (c) => ((r.code = c), r);
  r.json = (b) => ((r.body = b), r);
  r.end = () => r;
  return r;
}

test("only the app may post", async () => {
  const r = res();
  await handler({ method: "POST", headers: { "user-agent": "curl/8" } }, r);
  assert.equal(r.code, 403);
  const g = res();
  await handler({ method: "GET", headers: {} }, g);
  assert.equal(g.code, 405);
});

test("stores a clean batch", async () => {
  process.env.DATABASE_URL = "postgres://fake";
  const calls = [];
  const sql = (strings, ...values) => {
    calls.push({ q: strings.join("?").replace(/\s+/g, " "), values });
    return Promise.resolve([]);
  };
  const body = {
    installId: ID,
    appVersion: "0.2.0",
    osVersion: "iOS-18.1",
    events: [{ name: "app_open", props: { streak: "3" }, at: Math.floor(Date.now() / 1000) }],
  };
  const text = JSON.stringify(body);
  const r = res();
  await handler(
    {
      method: "POST",
      headers: {
        "user-agent": "DiskPilot/0.2.0 (iPhone)",
        "content-length": String(text.length),
        "x-forwarded-for": "10.0.0.9",
      },
      body,
    },
    r,
    () => sql,
  );
  assert.equal(r.code, 204);
  const insert = calls.find((c) => c.q.startsWith("INSERT INTO ios_events"));
  assert.ok(insert, "rows inserted");
  assert.equal(insert.values[0], ID);
  assert.ok(!JSON.stringify(calls).includes("10.0.0.9"), "the IP address is never stored");
  delete process.env.DATABASE_URL;
});
