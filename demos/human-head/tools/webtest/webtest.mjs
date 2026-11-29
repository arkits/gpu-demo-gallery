// Drives the web build in headless Chrome: webtest.mjs <url> <out dir> <command> [gpu]
//   show   start, fps, menus, presets, keys
//   still  ?time=&preset= stills, for comparison with native frames
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
const { chromium } = createRequire(process.env.PLAYWRIGHT_FROM + "/")("playwright-core");

const [, , url, out, command, gpu = "webgpu"] = process.argv;
mkdirSync(out, { recursive: true });
const flags = { webgpu: ["--enable-unsafe-webgpu", "--enable-features=Vulkan"], webgl: [] }[gpu];
if (!flags) throw new Error(`unknown gpu ${gpu}`);
const problems = [];
const check = (ok, what) => {
  console.log(ok ? "ok  " : "FAIL", `[${gpu}]`, what);
  if (!ok) problems.push(what);
};
const browser = await chromium.launch({ channel: "chrome", headless: true, args: [...flags, "--mute-audio"] });
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
if (gpu === "webgl") await page.addInitScript(() => Object.defineProperty(Navigator.prototype, "gpu", { get: () => undefined }));
const uses = () => page.evaluate(() => {
  const c = document.getElementById("view");
  return c.getContext("webgpu") ? "webgpu" : c.getContext("webgl2") ? "webgl" : "nothing";
});
page.on("console", (m) => {
  if (m.type() === "error" || (m.type() === "warning" && /Invalid|Error while parsing WGSL|validation/i.test(m.text()))) check(false, `console: ${m.text().slice(0, 300)}`);
});
page.on("pageerror", (e) => check(false, `page: ${String(e).slice(0, 300)}`));
const shot = (name) => page.screenshot({ path: `${out}/${gpu}-${name}.png` });
const frames = (ms) => page.evaluate((ms) => new Promise((done) => {
  const start = performance.now();
  let n = 0, last = start, worst = 0;
  const tick = (now) => { n++; worst = Math.max(worst, now - last); last = now; now - start < ms ? requestAnimationFrame(tick) : done({ fps: n / ms * 1000, worst }); };
  requestAnimationFrame(tick);
}), ms);

const commands = {
  async show() {
    await page.goto(url);
    await page.waitForSelector("#play:not([hidden])", { timeout: 300000 });
    const begin = Date.now();
    await page.click("#play");
    await page.waitForFunction(() => window.demo, null, { timeout: 300000 });
    console.log("    ", `[${gpu}] ready ${Date.now() - begin} ms after Start`);
    check((await uses()) === gpu, `canvas uses ${await uses()}`);
    await page.waitForTimeout(1500);
    const f = await frames(3000);
    check(f.fps > 5, `scene: ${f.fps.toFixed(0)} fps, worst frame ${f.worst.toFixed(0)} ms`);
    await shot("start");
    // Menu (top left), then Shader FX, then the chrome slider half way.
    await page.mouse.click(30, 10);
    await page.waitForTimeout(300);
    await shot("menu");
    await page.mouse.click(60, 80);
    await page.waitForTimeout(300);
    await shot("shaderfx");
    // Preset 3 (bottom left row).
    await page.mouse.click(180, 800 - 37);
    await page.waitForTimeout(500);
    await shot("preset3");
    await page.keyboard.press("2");
    await page.waitForTimeout(300);
    await shot("key2");
    await page.keyboard.press("0");
    await page.keyboard.press("w");
    await page.waitForTimeout(300);
    await shot("wire");
    await page.keyboard.press("w");
    // A left drag turns the camera.
    await page.mouse.move(640, 400);
    await page.mouse.down();
    await page.mouse.move(740, 420, { steps: 5 });
    await page.mouse.up();
    await page.waitForTimeout(300);
    await shot("drag");
  },
  async still() {
    for (const [p, t] of [[0, 0], [2, 0], [4, 10]]) {
      await page.goto(`${url}?time=${t}&preset=${p}`);
      await page.waitForFunction(() => Number(document.documentElement.dataset.done) >= 3, null, { timeout: 300000 });
      await shot(`still-p${p}-t${t}`);
    }
  },
};
try {
  await commands[command]();
} catch (e) {
  check(false, String(e).slice(0, 300));
}
await browser.close();
console.log(problems.length ? `${problems.length} problem(s)` : "all good");
process.exit(problems.length ? 1 : 0);
