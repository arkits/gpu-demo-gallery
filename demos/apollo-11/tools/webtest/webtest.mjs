// Drives the web build in headless Chrome: webtest.mjs <url> <out dir>
// Downloads the pack, starts, and saves screenshots at points of the camera
// sequence (set by time), checking the console for WebGPU errors.
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
const { chromium } = createRequire(process.env.PLAYWRIGHT_FROM + "/")("playwright-core");

const [, , url, out] = process.argv;
mkdirSync(out, { recursive: true });
const problems = [];
const check = (ok, what) => {
  console.log(ok ? "ok  " : "FAIL", what);
  if (!ok) problems.push(what);
};
const browser = await chromium.launch({ channel: "chrome", headless: true, args: ["--enable-unsafe-webgpu", "--mute-audio"] });
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
const bad = (m) => m.type() === "error" || (m.type() === "warning" && /Invalid|While (encoding|calling|validating)/.test(m.text()));
page.on("console", (m) => bad(m) ? check(false, `console: ${m.text().slice(0, 400)}`) : console.log("     " + m.type(), m.text().slice(0, 200)));
page.on("pageerror", (e) => check(false, `page: ${String(e).slice(0, 400)}`));
const frames = (ms) => page.evaluate((ms) => new Promise((done) => {
  const start = performance.now();
  let n = 0, last = start, worst = 0;
  const tick = (now) => {
    n++; worst = Math.max(worst, now - last); last = now;
    now - start < ms ? requestAnimationFrame(tick) : done({ fps: n / ms * 1000, worst });
  };
  requestAnimationFrame(tick);
}), ms);
try {
  const t0 = Date.now();
  await page.goto(url);
  await page.waitForSelector("#play:not([hidden])", { timeout: 900000 });
  console.log("     downloaded in", Date.now() - t0, "ms");
  const t1 = Date.now();
  await page.click("#play");
  await page.waitForFunction(() => window.demo, null, { timeout: 600000 });
  console.log("     started in", Date.now() - t1, "ms");
  await page.waitForTimeout(2000);
  const f = await frames(3000);
  check(f.fps > 10, `${f.fps.toFixed(0)} fps, worst frame ${f.worst.toFixed(0)} ms`);
  for (const t of [3, 17, 25, 40]) {
    await page.evaluate((t) => { const p = window.demo.player; p.set_time(t); if (!p.paused()) p.toggle_pause(); }, t);
    await page.waitForTimeout(800);
    await page.screenshot({ path: `${out}/web-${t}.png` });
  }
  const missing = await page.evaluate(() => window.demo.player.missing());
  if (missing) console.log("     missing:", missing.replace(/\n/g, ", "));
} catch (e) {
  check(false, e.message);
}
// Closing Chrome with a live WebGPU device can hang: give it a moment.
await Promise.race([browser.close(), new Promise((r) => setTimeout(r, 5000))]);
process.exit(problems.length ? 1 : 0);
