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
  // The buttons repeat while held, as the original's keys do.
  const wetter = page.locator("#modes button", { hasText: "Wetter" });
  await wetter.click();
  check((await dry()) === 104, `a click on Wetter steps once: ${await report()}`);
  await wetter.hover();
  await page.mouse.down();
  await page.waitForTimeout(1200);
  await page.mouse.up();
  const held = await dry();
  check(held >= 140, `holding Wetter keeps going: ${held}`);
  await page.waitForTimeout(300);
  check((await dry()) === held, `and stops on release: ${await report()}`);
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
