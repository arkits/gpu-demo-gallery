// ATI Rage Dawning in the browser: the show starts at once and goes through the chapters.
export const sound = "cleofin1-6s";
const time = (r) => Number(r.match(/ t ([\d.]+)/)[1]);
export async function actions({ page, check, report }) {
  const a = await report();
  check(a.startsWith("Canyon"), `starts in the canyon: ${a}`);
  await page.waitForTimeout(1500);
  const b = await report();
  check(time(b) > time(a), `the show goes on: ${b}`);
  await page.keyboard.press("r");
  await page.waitForTimeout(200);
  check(time(await report()) < time(b), "r restarts");
}
