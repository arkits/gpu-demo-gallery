// Drives the web build in headless Chrome: webtest.mjs <url> <out dir>
// Starts the demo, holds thrust, and saves screenshots.
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
const { chromium } = createRequire(process.env.PLAYWRIGHT_FROM + "/")("playwright-core");
const [, , url, out] = process.argv;
mkdirSync(out, { recursive: true });
const problems = [];
const check = (ok, what) => { console.log(ok ? "ok  " : "FAIL", what); if (!ok) problems.push(what); };
const browser = await chromium.launch({ channel: "chrome", headless: true, args: ["--enable-unsafe-webgpu", "--enable-features=Vulkan", "--mute-audio"] });
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
page.on("console", (m) => { if (m.type() === "error" || /Invalid|Error while parsing WGSL|validation/i.test(m.text())) check(false, `console: ${m.text().slice(0, 400)}`); });
page.on("pageerror", (e) => check(false, `page: ${String(e).slice(0, 400)}`));
const frames = (ms) => page.evaluate((ms) => new Promise((done) => {
  const start = performance.now(); let n = 0, last = start, worst = 0;
  const tick = (now) => { n++; worst = Math.max(worst, now - last); last = now; now - start < ms ? requestAnimationFrame(tick) : done({ fps: n / ms * 1000, worst }); };
  requestAnimationFrame(tick);
}), ms);
await page.goto(url);
await page.waitForSelector("#play:not([hidden])", { timeout: 600000 });
const begin = Date.now();
await page.click("#play");
await page.waitForFunction(() => window.demo, null, { timeout: 600000 });
console.log("     ready", Date.now() - begin, "ms after Start");
await page.waitForTimeout(1000);
const f = await frames(3000);
check(f.fps > 5, `idle: ${f.fps.toFixed(0)} fps, worst ${f.worst.toFixed(0)} ms`);
await page.screenshot({ path: `${out}/start.png` });
await page.keyboard.press("ArrowRight");
await page.keyboard.down("ArrowUp");
await page.waitForTimeout(8000);
await page.screenshot({ path: `${out}/run.png` });
// BLAST=1: press b (the bridge demolition) and measure through the collapse.
if (process.env.BLAST) {
  await page.keyboard.press("b");
  const b = await frames(5000);
  check(b.fps > 5, `demolition: ${b.fps.toFixed(0)} fps, worst ${b.worst.toFixed(0)} ms`);
  await page.screenshot({ path: `${out}/blast.png` });
}
// RUN_SECS=24: keep going through the shack (≈13 s) and bridge (≈20 s) breaking.
const more = Number(process.env.RUN_SECS || 0) * 1000 - 8000;
if (more > 0) {
  await page.waitForTimeout(Math.max(0, more - 10000));
  const g = await frames(10000);
  check(g.fps > 5, `breaking: ${g.fps.toFixed(0)} fps, worst ${g.worst.toFixed(0)} ms`);
  await page.screenshot({ path: `${out}/late.png` });
}
await page.keyboard.up("ArrowUp");
await browser.close();
if (problems.length) { console.log(problems.length, "problems"); process.exit(1); }
