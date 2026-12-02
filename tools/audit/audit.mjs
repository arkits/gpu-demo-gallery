// Looks at demo pages in headless Chrome, one after another:
//
//   node tools/audit/audit.mjs OUT webgpu|webgl NAME=URL...
//
// For each page: presses Start when there is one, then at each of STAMPS
// seconds (default 4,15,30) measures two seconds of frames and takes a
// screenshot OUT/NAME-GPU-SECONDS.png. Console errors, failed requests, the
// time to the Start button and to a running demo, and the frame rates go to
// OUT/results-GPU.json and, a line a page, to standard output. A page already
// in the results is skipped unless FORCE is set, so a stopped run goes on.
//
// webgl hides navigator.gpu from the page, to see what a browser without
// WebGPU gets. VIEW=1440x900 and DPR=2 give another window. Two runs at once
// share the GPU and lower each other's frame rates.
//
// Needs installed Chrome and playwright-core: PLAYWRIGHT_FROM is the folder
// whose node_modules has it (any port's target/tools/webtest after
// `scripts/dev.sh webtest`). The live pages, from the gallery's own list:
//
//   grep -o 'https://[a-z0-9-]*-port.pages.dev/[a-z0-9-]*/\?' web/index.html |
//     sort -u | sed -E 's|https://([a-z0-9-]*)-port.pages.dev/([a-z0-9-]*)/?|\1\2=&|'
import { createRequire } from "node:module";
import { mkdirSync, writeFileSync, existsSync, readFileSync } from "node:fs";
const { chromium } = createRequire(process.env.PLAYWRIGHT_FROM + "/")("playwright-core");

const [, , out, gpu, ...targets] = process.argv;
mkdirSync(out, { recursive: true });
const flags = gpu === "webgpu" ? ["--enable-unsafe-webgpu"] : [];
const launch = () => chromium.launch({ channel: "chrome", headless: true, args: [...flags, "--mute-audio"] });
const within = (p, ms) => Promise.race([p, new Promise((r) => setTimeout(() => r("timeout"), ms))]);
const resultsPath = `${out}/results-${gpu}.json`;
const results = existsSync(resultsPath) ? JSON.parse(readFileSync(resultsPath, "utf8")) : {};
const stamps = (process.env.STAMPS || "4,15,30").split(",").map(Number);

const frames = (page, ms) => page.evaluate((ms) => new Promise((done) => {
  const start = performance.now();
  let n = 0, last = start, worst = 0;
  const tick = (now) => {
    n++; worst = Math.max(worst, now - last); last = now;
    now - start < ms ? requestAnimationFrame(tick) : done({ fps: +(n / ms * 1000).toFixed(1), worst: +worst.toFixed(0) });
  };
  requestAnimationFrame(tick);
}), ms);

for (const target of targets) {
  const [name, url] = target.split("=");
  if (results[name] && !process.env.FORCE) continue;
  const r = { url, errors: [], warnings: [], failed: [], bytes: 0 };
  // A browser for each page: a heavy page must not be able to stall the rest.
  const browser = await launch();
  const [vw, vh] = (process.env.VIEW || "1280x720").split("x").map(Number);
  const context = await browser.newContext({ viewport: { width: vw, height: vh }, deviceScaleFactor: +(process.env.DPR || 1) });
  const page = await context.newPage();
  if (gpu === "webgl") await page.addInitScript(() => Object.defineProperty(Navigator.prototype, "gpu", { get: () => undefined }));
  page.on("console", (m) => {
    const t = m.text().slice(0, 400);
    if (m.type() === "error") r.errors.push(t);
    else if (m.type() === "warning") { if (r.warnings.length < 12) r.warnings.push(t); }
  });
  page.on("pageerror", (e) => r.errors.push("page: " + String(e).slice(0, 400)));
  page.on("requestfailed", (q) => r.failed.push(`${q.url().slice(0, 160)} ${q.failure()?.errorText}`));
  page.on("response", (s) => {
    if (s.status() >= 400) r.failed.push(`${s.status()} ${s.url().slice(0, 160)}`);
    const len = +(s.headers()["content-length"] || 0); r.bytes += len;
  });
  try {
    const t0 = Date.now();
    await page.goto(url, { waitUntil: "load", timeout: 60000 });
    r.title = await page.title();
    // A start button, when the page has one: wait for it to be enabled, then press it.
    const sel = "#play, button#start, button#begin";
    if (await page.locator(sel).count()) {
      const start = page.locator(sel).first();
      try {
        await start.waitFor({ state: "visible", timeout: 150000 });
        await page.waitForFunction((sel) => !document.querySelector(sel).disabled, sel, { timeout: 60000 });
        r.buttonAfter = Date.now() - t0;
        await start.click({ timeout: 5000 });
        r.clicked = true;
      } catch (e) {
        r.clicked = false;
        r.startNote = String(e).slice(0, 160);
      }
    } else r.clicked = "no button";
    const t1 = Date.now();
    try {
      await page.waitForFunction(() => window.demo || window.player || window.app, null, { timeout: r.clicked === true ? 120000 : 8000 });
      r.readyAfter = Date.now() - t1;
    } catch { r.readyAfter = null; }
    r.uses = await page.evaluate(() => {
      const c = document.querySelector("canvas");
      if (!c) return "no canvas";
      try { return c.getContext("webgpu") ? "webgpu" : c.getContext("webgl2") ? "webgl" : "nothing"; } catch (e) { return "error " + e; }
    });
    const tRun = Date.now();
    r.fps = [];
    for (const s of stamps) {
      const wait = s * 1000 - (Date.now() - tRun) - 2000;
      if (wait > 0) await page.waitForTimeout(wait);
      const f = await within(frames(page, 2000), 30000);
      r.fps.push(f === "timeout" ? { fps: 0, worst: 30000 } : f);
      await within(page.screenshot({ path: `${out}/${name}-${gpu}-${s}.png` }), 30000);
    }
    r.text = (await page.evaluate(() => document.body.innerText)).replace(/\s+/g, " ").slice(0, 300);
  } catch (e) {
    r.errors.push("audit: " + String(e).slice(0, 300));
    try { await page.screenshot({ path: `${out}/${name}-${gpu}-fail.png` }); } catch {}
  }
  if (await within(context.close(), 15000) === "timeout") r.errors.push("audit: the page did not close");
  await within(browser.close(), 15000);
  r.errors = [...new Set(r.errors)].slice(0, 12);
  r.failed = [...new Set(r.failed)].slice(0, 12);
  r.warnings = [...new Set(r.warnings)];
  results[name] = r;
  writeFileSync(resultsPath, JSON.stringify(results, null, 1));
  console.log(name, JSON.stringify({ e: r.errors.length, f: r.failed.length, uses: r.uses, ready: r.readyAfter, btn: r.buttonAfter, fps: r.fps?.map((f) => f.fps), worst: Math.max(...(r.fps ?? []).map((f) => f.worst)), mb: +(r.bytes / 1e6).toFixed(1) }));
}
process.exit(0);
