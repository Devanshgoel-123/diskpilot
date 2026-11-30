// POST /api/events: anonymous usage counts from DiskPilot for iPhone, when
// "Share anonymous usage" is on in the app (the default). Each install sends
// a random ID made on the phone, the app and iOS versions, and short event
// names with a few small values, e.g. bin_emptied {items: "12", size: "1-5GB"}.
// No email, advertising ID, IP address, photo or file name is stored. Rows
// older than 400 days are deleted. See /iphone/privacy.
import { neon } from "@neondatabase/serverless";

const INSTALL_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const VERSION = /^[0-9A-Za-z.+-]{1,32}$/;
const KEY = /^[a-z_]{1,24}$/;
const VALUE = /^[0-9A-Za-z .,<>+_-]{0,40}$/;
/** The only events the app sends; anything else is dropped. */
export const EVENTS = new Set([
  "app_open",
  "today_opened",
  "deck",
  "bin_emptied",
  "alerts",
  "notification_opened",
  "ad_shown",
  "ad_rewarded",
  "recap_shared",
]);
const MAX_EVENTS = 100;
const MAX_PROPS = 6;
const MAX_BODY = 32 * 1024;
const KEEP_DAYS = 400;

// Per-instance, in memory only: no IP address is stored.
const WINDOW_MS = 10 * 60 * 1000;
const PER_WINDOW = 30;
const hits = new Map();
export function limited(ip, now = Date.now()) {
  if (hits.size > 10_000) hits.clear();
  const h = hits.get(ip);
  if (!h || now - h.start > WINDOW_MS) {
    hits.set(ip, { start: now, n: 1 });
    return false;
  }
  h.n += 1;
  return h.n > PER_WINDOW;
}

/** The batch with everything unexpected removed, or null if it isn't the app's. */
export function cleanBatch(body, now = Date.now()) {
  if (!body || typeof body !== "object" || !Array.isArray(body.events)) return null;
  if (typeof body.installId !== "string" || !INSTALL_ID.test(body.installId)) return null;
  const version = (v) => (typeof v === "string" && VERSION.test(v) ? v : null);
  const events = [];
  for (const e of body.events.slice(0, MAX_EVENTS)) {
    if (!e || typeof e !== "object" || !EVENTS.has(e.name)) continue;
    // Within the last 30 days and not in the future (a little clock skew is fine).
    const at = Number(e.at);
    if (!Number.isFinite(at) || at * 1000 > now + 3600_000 || at * 1000 < now - 30 * 86400_000)
      continue;
    const props = {};
    if (e.props && typeof e.props === "object") {
      for (const [k, v] of Object.entries(e.props).slice(0, MAX_PROPS)) {
        if (KEY.test(k) && typeof v === "string" && VALUE.test(v)) props[k] = v;
      }
    }
    events.push({ name: e.name, props, at: Math.floor(at) });
  }
  return {
    installId: body.installId,
    appVersion: version(body.appVersion),
    osVersion: version(body.osVersion),
    events,
  };
}

let tableReady = false;

export default async function handler(req, res, sqlFor = neon) {
  res.setHeader("Cache-Control", "no-store");
  if (req.method !== "POST") {
    res.setHeader("Allow", "POST");
    return res.status(405).json({ error: "Use POST." });
  }
  if (!/^DiskPilot\//.test(req.headers["user-agent"] ?? "")) {
    return res.status(403).json({ error: "Only the DiskPilot app sends events." });
  }
  const length = Number(req.headers["content-length"]);
  if (req.headers["transfer-encoding"] || !Number.isFinite(length) || length > MAX_BODY) {
    return res.status(413).json({ error: "Too large." });
  }
  const ip =
    String(req.headers["x-forwarded-for"] ?? "")
      .split(",")[0]
      .trim() || "unknown";
  if (limited(ip)) {
    res.setHeader("Retry-After", "600");
    return res.status(429).json({ error: "Too many requests." });
  }
  const url = process.env.DATABASE_URL ?? process.env.POSTGRES_URL;
  if (!url) return res.status(503).json({ error: "Events are not set up yet." });

  let body = req.body;
  if (typeof body === "string") {
    try {
      body = JSON.parse(body);
    } catch {
      body = null;
    }
  }
  const batch = cleanBatch(body);
  if (!batch) return res.status(400).json({ error: "Not a DiskPilot batch." });
  if (batch.events.length === 0) return res.status(204).end();

  try {
    const sql = sqlFor(url);
    if (!tableReady) {
      await sql`CREATE TABLE IF NOT EXISTS ios_events (
        id bigserial PRIMARY KEY,
        install_id text NOT NULL,
        name text NOT NULL,
        props jsonb NOT NULL DEFAULT '{}',
        at timestamptz NOT NULL,
        app_version text,
        os_version text,
        received timestamptz NOT NULL DEFAULT now()
      )`;
      await sql`CREATE INDEX IF NOT EXISTS ios_events_name_at ON ios_events (name, at)`;
      await sql`CREATE INDEX IF NOT EXISTS ios_events_install ON ios_events (install_id, at)`;
      await sql`DELETE FROM ios_events WHERE at < now() - make_interval(days => ${KEEP_DAYS})`;
      tableReady = true;
    }
    const rows = batch.events;
    await sql`INSERT INTO ios_events (install_id, name, props, at, app_version, os_version)
      SELECT ${batch.installId}, e.name, e.props, to_timestamp(e.at), ${batch.appVersion}, ${batch.osVersion}
      FROM jsonb_to_recordset(${JSON.stringify(rows)}::jsonb) AS e(name text, props jsonb, at bigint)`;
    return res.status(204).end();
  } catch (e) {
    console.error("events failed", e?.code ?? e?.name ?? "error");
    return res.status(500).json({ error: "Could not save events." });
  }
}
