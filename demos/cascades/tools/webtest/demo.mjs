export const sound = "audio/bkg1.ogg";
export async function actions({ page, check, report, shot }) {
  const r = await report();
  check(/^t [\d.]+ frame \d+ auto 1/.test(r), `begins on autopilot: ${r}`);
  await page.waitForTimeout(3000);
  await shot("autopilot");
  check(/bugs [1-9]/.test(await report()), `dragonflies drawn: ${await report()}`);
  await page.keyboard.press("h");
  await page.waitForTimeout(400);
  check(/help 1[01]\./.test(await report()), `help shows: ${await report()}`);
  await shot("help");
  await page.keyboard.press("h");
  await page.keyboard.press("s");
  await page.waitForTimeout(300);
  await shot("sliders");
  await page.keyboard.press("s");
  await page.click('#modes [data-key="g"]');
  await page.waitForTimeout(3000);
  await shot("newrock");
  const f = Number((await report()).match(/frame (\d+)/)[1]);
  await page.waitForTimeout(500);
  check(Number((await report()).match(/frame (\d+)/)[1]) > f, `keeps going: ${await report()}`);
}
