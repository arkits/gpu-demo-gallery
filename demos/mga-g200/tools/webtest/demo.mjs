export const sound = "matrox";
const pass = (r) => Number(r.match(/pass ([\d.]+)s/)[1]);
export async function actions({ page, check, report, shot }) {
  const first = await report();
  check(first.includes("seabed"), `reports the loop: ${first}`);
  await page.waitForTimeout(1000);
  const later = await report();
  check(pass(later) > pass(first), `the demo goes on: ${later}`);
  await page.keyboard.press(" ");
  const a = await report();
  await page.waitForTimeout(400);
  check((await report()) === a, `space pauses: ${a}`);
  await page.keyboard.press(" ");
  await page.waitForTimeout(300);
  await shot("running");
}
