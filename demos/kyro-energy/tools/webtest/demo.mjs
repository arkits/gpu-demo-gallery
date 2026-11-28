export const sound = null;
export async function actions({ page, check, report, shot }) {
  const first = await report();
  check(first.startsWith("frame "), `reports the frame: ${first}`);
  await page.waitForTimeout(1000);
  const later = await report();
  check(Number(later.match(/frame (\d+)/)[1]) > Number(first.match(/frame (\d+)/)[1]), `the animation goes on: ${later}`);
  await page.keyboard.press(" ");
  const a = await report();
  await page.waitForTimeout(400);
  check((await report()) === a, `space pauses: ${a}`);
  await page.keyboard.press(" ");
  await shot("bottle");
  const dry = async () => Number((await report()).match(/dry (\d+)/)[1]);
  await page.keyboard.press("t");
  check((await dry()) === 102, `t wets the glass by 2: ${await report()}`);
  // The slider follows the keys and sets the value.
  const slider = page.locator("#sliders input");
  const set = (v) => slider.evaluate((e, v) => { e.value = v; e.dispatchEvent(new Event("input")); }, v);
  await page.waitForTimeout(100);
  check(Number(await slider.inputValue()) === 102, `the slider follows t: ${await slider.inputValue()}`);
  await set("200");
  check((await dry()) === 200, `the slider sets the shine: ${await report()}`);
  await set("0");
  check((await dry()) === 0, `down to none: ${await report()}`);
  await set("154");
  const held = await dry();
  // Pressing down again a key already down is how Playwright sends the repeats.
  for (let i = 0; i < 20; i++) await page.keyboard.down("g");
  await page.keyboard.up("g");
  check((await dry()) === held - 40, `holding g dries it, repeats too: ${await report()}`);
  for (let i = 0; i < 3; i++) await page.keyboard.down(" ");
  await page.keyboard.up(" ");
  const a2 = await report();
  await page.waitForTimeout(300);
  check((await report()) === a2, `a held space toggles once: ${a2}`);
  await page.keyboard.press(" ");
}
