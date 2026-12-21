// Takes the Microsoft Store listing screenshots: drives an installed DiskPilot
// on a Windows runner through WebView2's DevTools port, scans the home folder
// (filled with sample data by store-screenshots.yml) and saves each page as a
// PNG at 1366x768, rendered at 2x, in light and dark.
import { mkdirSync, writeFileSync, appendFileSync } from "node:fs";
import { join } from "node:path";

const OUT = process.argv[2] ?? "store-screenshots";
for (const d of ["light", "dark"]) mkdirSync(join(OUT, d), { recursive: true });
const log = (...a) => {
  const line = a.join(" ");
  console.log(line);
  appendFileSync(join(OUT, "log.txt"), line + "\n");
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function target() {
  for (let i = 0; i < 60; i++) {
    try {
      const list = await (await fetch("http://127.0.0.1:9222/json")).json();
      const page = list.find((t) => t.type === "page");
      if (page) return page;
    } catch {
      /* not up yet */
    }
    await sleep(1000);
  }
  throw new Error("no WebView2 page on port 9222");
}

const page = await target();
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r, j) => {
  ws.onopen = r;
  ws.onerror = j;
});
let id = 0;
const pending = new Map();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
};
const send = (method, params = {}) =>
  new Promise((r) => {
    const n = ++id;
    pending.set(n, r);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
const evaluate = async (expression) =>
  (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result
    ?.result?.value;

await send("Runtime.enable");
await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", {
  width: 1366,
  height: 768,
  deviceScaleFactor: 2,
  mobile: false,
});

async function ctrl(key) {
  const code = /^[0-9]$/.test(key) ? "Digit" + key : "Key" + key.toUpperCase();
  const base = { modifiers: 2, key, code, windowsVirtualKeyCode: key.toUpperCase().charCodeAt(0) };
  await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
}
const escape = async () => {
  const k = { key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 };
  await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...k });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...k });
};
const clickText = (re) =>
  evaluate(`(() => {
    const re = ${re};
    const el = [...document.querySelectorAll('button, [role=button], [role=tab], a')].find(b => re.test(b.innerText.trim()) && !b.disabled);
    if (el) { el.click(); return el.innerText.trim(); }
    return null;
  })()`);

async function settle(name, ms = 240_000) {
  const t = Date.now();
  for (;;) {
    const loading = await evaluate(
      "!!document.querySelector('main .animate-pulse, main .animate-spin, [aria-busy=true]') || /Analyzing|Loading|Reading|Scanning/i.test(document.querySelector('main')?.innerText ?? '')",
    );
    if (!loading) break;
    if (Date.now() - t > ms) {
      log(`${name}: still loading after ${ms / 1000} s`);
      return;
    }
    await sleep(2000);
  }
}

async function snap(name) {
  await sleep(1500);
  await evaluate("document.querySelector('main')?.scrollTo(0, 0); window.scrollTo(0, 0)");
  await sleep(300);
  const shot = await send("Page.captureScreenshot", { format: "png" });
  if (shot.result?.data)
    writeFileSync(join(OUT, name + ".png"), Buffer.from(shot.result.data, "base64"));
  const text = (await evaluate("document.body.innerText")) ?? "";
  writeFileSync(join(OUT, name + ".txt"), text);
  log(`[${name}]`, text.replace(/\s+/g, " ").slice(0, 300));
}

await sleep(4000);
for (let i = 0; i < 3; i++) {
  if (!(await evaluate("!!document.querySelector('[role=dialog]')"))) break;
  const clicked = await clickText("/^(Got it|Continue|Close|Done|Skip|Not now|OK)$/i");
  log("dialog button:", clicked);
  if (!clicked) await escape();
  await sleep(800);
}
await snap("00-launch");

const scanBtn = await clickText("/^(Scan|Scan now|Start scan|Scan (my|this|the|home).*|Scan again)$/i");
log("scan button:", scanBtn);
if (!scanBtn) await ctrl("r");
await sleep(3000);
const t0 = Date.now();
while (
  await evaluate(
    "/Scanning|Stop the scan|files so far|Stop scan/i.test(document.body.innerText) || !!document.querySelector('[aria-busy=true]')",
  )
) {
  if (Date.now() - t0 > 10 * 60_000) break;
  await sleep(3000);
}
log("scan took", Math.round((Date.now() - t0) / 1000), "s");

// Warm the slower pages once so both themes capture them ready.
for (const k of ["5", "3"]) {
  await ctrl(k);
  await sleep(1000);
  await settle("warm " + k);
}
await ctrl("3");
await sleep(800);
log("find duplicates:", await clickText("/^Find duplicates$/i"));
await sleep(2000);
await settle("duplicates");

for (const theme of ["light", "dark"]) {
  await send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-color-scheme", value: theme }],
  });
  await evaluate(
    `document.documentElement.classList.toggle('dark', ${theme === "dark"}); document.documentElement.style.colorScheme = '${theme}'`,
  );
  for (const [key, name] of [
    ["1", "1-overview"],
    ["7", "2-cleanup"],
    ["3", "3-duplicates"],
    ["2", "4-storage"],
    ["5", "5-developer-tools"],
    ["4", "6-applications"],
  ]) {
    await ctrl(key);
    await sleep(1000);
    await settle(name);
    await snap(`${theme}/${name}`);
  }
}
ws.close();
