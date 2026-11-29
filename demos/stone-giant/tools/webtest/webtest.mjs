// Drives the web build in headless Chrome: webtest.mjs <url> <out dir>
// Downloads the pack, starts, waits through the loading screens to the idle
// view, runs the benchmark a while, and saves screenshots on the way.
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
page.on("console", (m) => bad(m) && check(false, `console: ${m.text().slice(0, 300)}`));
page.on("pageerror", (e) => check(false, `page: ${String(e).slice(0, 300)}`));
const shot = (name) => page.screenshot({ path: `${out}/web-${name}.png` });
const state = () => page.evaluate(() => window.demo.player.state());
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
  await page.waitForSelector("#play:not([hidden])", { timeout: 600000 });
  console.log("     downloaded in", Date.now() - t0, "ms");
  await page.click("#play");
  await page.waitForFunction(() => window.demo, null, { timeout: 120000 });
  await page.waitForTimeout(3000);
  await shot("load");
  await page.waitForFunction(() => window.demo.player.state() === "Idle", null, { timeout: 120000, polling: 500 });
  await page.waitForTimeout(3000);
  const f = await frames(3000);
  check(f.fps > 20, `idle ${f.fps.toFixed(0)} fps, worst frame ${f.worst.toFixed(0)} ms`);
  await shot("idle");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(15000);
  check((await state()) === "Play", `benchmark runs: ${await state()}`);
  await shot("play");
} catch (e) {
  check(false, e.message);
}
await browser.close();
process.exit(problems.length ? 1 : 0);
