import { expect, test } from "@playwright/test";

for (const theme of ["light", "dark", "amoled"]) {
  test(`gallery ${theme} visual baseline`, async ({ page }) => {
    await page.goto("/?gallery=1");
    await page.evaluate((value) => {
      document.documentElement.dataset.theme = value;
      localStorage.setItem("boru-theme", value);
    }, theme);
    await expect(page.getByTestId("component-gallery")).toBeVisible();
    await expect(page.locator("[data-story]")).toHaveCount(6);
    await expect(page.getByTestId("room-general")).toBeVisible();
    await expect(page.getByRole("progressbar")).toHaveAttribute(
      "aria-valuenow",
      "68",
    );
    await expect(page).toHaveScreenshot(`gallery-${theme}.png`, {
      fullPage: true,
      animations: "disabled",
    });
  });
}

test("dialog preview opens and closes", async ({ page }) => {
  await page.goto("/?gallery=1");
  await page.getByTestId("open-dialog").click();
  await expect(page.getByTestId("confirmation-dialog")).toBeVisible();
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByTestId("confirmation-dialog")).toBeHidden();
});

test("all story variants render with deterministic fixtures", async ({
  page,
}) => {
  await page.goto("/?gallery=1");
  await expect(page.getByTestId("component-gallery")).toBeVisible();
  await expect(page.locator("[data-story]")).toHaveCount(6);
});
