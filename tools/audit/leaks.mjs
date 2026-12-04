// Watches demo pages for memory that grows while they play: the wasm memory,
// the JS heap and GPU objects made (buffers, textures, and bytes in buffers).
//
//   node tools/audit/leaks.mjs SECONDS NAME=URL...
//
// wgpu on the web does nothing when a buffer or texture is dropped, so one made
// every frame is held until garbage collection and phones run out of memory
// (Sentry 2026-12-03). A steady demo should make GPU objects while it loads and
// then (almost) none. Same setup as audit.mjs: PLAYWRIGHT_FROM, installed Chrome.
import { createRequire } from "node:module";
const { chromium } = createRequire(process.env.PLAYWRIGHT_FROM + "/")("playwright-core");

const [, , seconds, ...targets] = process.argv;
const probe = () => {
  const count = { buffers: 0, bufferBytes: 0, textures: 0, destroyed: 0, destroyedBytes: 0 };
  window.__gpuMade = count;
  const wrap = (proto, name, f) => {
    const orig = proto[name];
    proto[name] = function (desc) { f(desc); return orig.call(this, desc); };
  };
  if (window.GPUDevice) {
    wrap(GPUDevice.prototype, "createBuffer", (d) => { count.buffers++; count.bufferBytes += d.size; });
    wrap(GPUDevice.prototype, "createTexture", () => count.textures++);
    const destroy = GPUBuffer.prototype.destroy;
    GPUBuffer.prototype.destroy = function () { count.destroyed++; count.destroyedBytes += this.size; return destroy.call(this); };
  }
  const keep = (r) => { const i = r.instance ?? r; window.__wasmMemory ??= i.exports?.memory; return r; };
  for (const k of ["instantiate", "instantiateStreaming"]) {
    const orig = WebAssembly[k];
    WebAssembly[k] = (...a) => orig.apply(WebAssembly, a).then(keep);
  }
};
const sample = (page) => page.evaluate(() => ({
  wasmMB: +((window.__wasmMemory?.buffer.byteLength ?? 0) / 1e6).toFixed(0),
  heapMB: +(performance.memory.usedJSHeapSize / 1e6).toFixed(0),
  ...window.__gpuMade,
  bufferMB: +(window.__gpuMade.bufferBytes / 1e6).toFixed(1),
  // Buffer memory made and not destroyed: what garbage collection must free.
  liveMB: +((window.__gpuMade.bufferBytes - window.__gpuMade.destroyedBytes) / 1e6).toFixed(1),
}));

const browser = await chromium.launch({ channel: "chrome", headless: true, args: ["--enable-unsafe-webgpu", "--mute-audio"] });
for (const t of targets) {
  const [name, url] = t.split(/=(.*)/);
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  await page.addInitScript(probe);
  await page.goto(url);
  const play = page.locator("#play");
  await play.waitFor({ state: "visible", timeout: 120000 }).then(() => play.click()).catch(() => {});
  await page.waitForTimeout(15000);
  const first = await sample(page);
  const rows = [first];
  for (let s = 0; s < Number(seconds); s += 30) {
    await page.waitForTimeout(30000);
    rows.push(await sample(page));
  }
  const last = rows.at(-1);
  const per = (k) => ((last[k] - first[k]) / (Number(seconds) || 1)).toFixed(2);
  console.log(`${name}: after load ${JSON.stringify(first)}`);
  console.log(`${name}: per second after load: buffers ${per("buffers")}, buffer MB ${per("bufferMB")}, textures ${per("textures")}, undestroyed MB ${per("liveMB")}, wasm MB ${per("wasmMB")}, heap MB ${per("heapMB")}`);
  await page.close();
}
await browser.close();
