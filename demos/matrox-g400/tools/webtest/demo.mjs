// The Matrox G400 Tech Demo in the browser: its own menu, the show, Escape back.
export const sound = "song";
const time = (r) => Number(r.match(/ t ([\d.]+)/)[1]);
export async function actions({ page, check, report }) {
  const first = await report();
  check(first.startsWith("Menu"), `starts in the menu: ${first}`);
  // "start DEMO mode": 192..368 x 96..128 of the 640x480 picture, centred in the canvas.
  const box = await page.locator("#view").boundingBox();
  const s = Math.min(box.width / 640, box.height / 480);
  const x = box.x + (box.width - 640 * s) / 2 + 280 * s;
  const y = box.y + (box.height - 480 * s) / 2 + 112 * s;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.up();
  await page.waitForTimeout(1500);
  const a = await report();
  check(a.startsWith("Show"), `start runs the show: ${a}`);
  await page.waitForTimeout(1000);
  const b = await report();
  check(time(b) > time(a), `the show goes on: ${b}`);
  await page.keyboard.press("Escape");
  await page.waitForTimeout(300);
  check((await report()).startsWith("Menu"), "Escape goes back to the menu");
}
