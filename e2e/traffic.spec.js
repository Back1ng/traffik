import { expect, test as base } from "@playwright/test";
import { example, TrafficWindow } from "./pages/traffic.js";

const test = base.extend({
  traffic: async ({ page }, use) => {
    await use(new TrafficWindow(page));
  },
});

test("shows sums for today, the calendar week and the calendar month", async ({ page, traffic }, info) => {
  await traffic.open(example());
  await expect(traffic.status).toHaveText("Учёт активен");
  await expect(traffic.regionTable.getByRole("row", { name: /Россия/ })).toContainText("5,7 ГБ");
  await expect(traffic.regionTable.getByRole("row", { name: /За рубежом/ })).toContainText("4,3 ГБ");
  await expect(traffic.regionTable.getByRole("row", { name: /Не определено/ })).toContainText("8 МБ");
  await expect(page.getByText("10,01 ГБ")).toBeVisible();
  await expect(page.getByText("16 декабря 2026")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBeLessThanOrEqual(670);
  await page.screenshot({ path: info.outputPath("today.png"), fullPage: true });

  await traffic.tab("Неделя").click();
  await expect(page.getByRole("heading", { name: "Трафик по дням" })).toBeVisible();
  await expect(page.getByText("14–16 декабря 2026")).toBeVisible();
  await expect(page.getByText("23,62 ГБ")).toBeVisible();
  await expect(page.getByRole("group").getByRole("button")).toHaveCount(7);

  await traffic.tab("Неделя").press("ArrowRight");
  await expect(traffic.tab("Месяц")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByText("1–16 декабря 2026")).toBeVisible();
  await expect(page.getByText("129,62 ГБ")).toBeVisible();
  await expect(page.getByRole("group").getByRole("button")).toHaveCount(31);
  await page.screenshot({ path: info.outputPath("month.png"), fullPage: true });
});

test("shows a chart value with the pointer and the keyboard", async ({ page, traffic }, info) => {
  await traffic.open(example());
  const hour = page.getByRole("button", { name: /11:00 – 11:59/ });
  await hour.hover();
  const tooltip = page.getByRole("tooltip");
  await expect(tooltip).toContainText("530 МБ");
  await expect(tooltip).toContainText("880 МБ");
  await page.screenshot({ path: info.outputPath("tooltip.png"), fullPage: true });
  await hour.press("ArrowRight");
  await expect(tooltip).toContainText("12:00 – 12:59");
  await page.keyboard.press("Escape");
  await expect(tooltip).toBeHidden();
});

test("never asks for elevated rights automatically", async ({ page, traffic }, info) => {
  await traffic.open(example({ phase: "permission", blank: true }));
  await expect(traffic.status).toHaveText("Нужен доступ");
  await expect(page.getByText("График появится после запуска счётчика")).toBeVisible();
  expect(await traffic.commands()).toEqual([]);
  expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBeLessThanOrEqual(670);
  await page.screenshot({ path: info.outputPath("permission.png"), fullPage: true });
  await page.getByRole("button", { name: "Разрешить" }).click();
  await expect(traffic.status).toHaveText("Учёт активен");
  expect(await traffic.commands()).toEqual([{ name: "start_meter", args: { elevated: true } }]);
  await expect(page.getByRole("button", { name: "Разрешить" })).toBeHidden();
});

test("without Npcap still shows past totals and provides a driver link", async ({ page, traffic }) => {
  await traffic.open(example({ phase: "missingDriver", platform: "windows" }));
  await expect(traffic.status).toHaveText("Нужен Npcap");
  await expect(page.getByText("10,01 ГБ")).toBeVisible();
  await page.getByRole("button", { name: "Скачать Npcap" }).click();
  await page.getByRole("button", { name: "Проверить снова" }).click();
  await expect(traffic.status).toHaveText("Учёт активен");
  expect(await traffic.commands()).toEqual([
    { name: "open_reference", args: { name: "npcap" } },
    { name: "start_meter", args: { elevated: false } },
  ]);
});

test("changing login preferences is explicit and recovers from failure", async ({ page, traffic }, info) => {
  await traffic.open(example());
  await traffic.settings.click();
  await expect(traffic.dialog).toBeVisible();
  await expect(traffic.autostart).not.toBeChecked();
  await traffic.autostart.check();
  await expect(traffic.autostart).toBeChecked();
  await page.screenshot({ path: info.outputPath("settings.png") });
  await page.evaluate(() => { window.loginError = true; });
  await traffic.autostart.click();
  await expect(traffic.dialog.getByRole("alert")).toContainText("Доступ запрещён");
  await expect(traffic.autostart).toBeChecked();
  await page.keyboard.press("Escape");
  await expect(traffic.dialog).toBeHidden();
});

test("fits long readings at the minimum size in dark mode", async ({ page, traffic }, info) => {
  await page.setViewportSize({ width: 520, height: 540 });
  await page.emulateMedia({ colorScheme: "dark" });
  const data = example();
  data.summary.today.total = { russia: 999_990_000_000, abroad: 444_330_000_000, unknown: 100_040_000_000 };
  data.status.interfaces = ["Realtek PCIe GbE Family Controller", "Intel Wireless-AC Adapter 160MHz"];
  await traffic.open(data);
  await expect(traffic.regionTable).toContainText("999,99 ГБ");
  await page.screenshot({ path: info.outputPath("small.png"), fullPage: true });
  const size = await page.evaluate(() => ({
    width: document.documentElement.scrollWidth,
    height: document.documentElement.scrollHeight,
  }));
  expect(size.width).toBeLessThanOrEqual(520);
  expect(size.height).toBeLessThanOrEqual(540);
});

test("reports dropped packets and preserves statistics when offline", async ({ page, traffic }) => {
  const data = example();
  data.status.dropped = 27;
  await traffic.open(data);
  await expect(page.getByText("Расход может быть занижен")).toBeVisible();
  await traffic.settings.click();
  await expect(traffic.dialog).toContainText("Пропущено пакетов за этот запуск — 27");
  await traffic.dialog.getByRole("button", { name: "Готово" }).click();
  await page.evaluate(() => {
    window.meterData.status.phase = "offline";
    window.meterData.status.interfaces = [];
  });
  await expect(traffic.status).toHaveText("Нет подключения");
  await expect(page.getByText("10,01 ГБ")).toBeVisible();
});

test("keeps a cancellation visible on a Mac with a native title bar", async ({ page, traffic }) => {
  await page.setViewportSize({ width: 720, height: 642 });
  const data = example({ phase: "permission", blank: true });
  data.status.authorizationError = "Доступ не получен. Можно повторить запрос.";
  await traffic.open(data);
  await expect(page.getByText(data.status.authorizationError)).toBeVisible();
  await expect(page.getByText("График появится после запуска счётчика")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBeLessThanOrEqual(642);
  await page.getByRole("button", { name: "Разрешить" }).click();
  await expect(traffic.status).toHaveText("Учёт активен");
  await expect(page.getByText(data.status.authorizationError)).toBeHidden();
});

test("a failed restart stays visible across refreshes and a retry clears it", async ({ page, traffic }) => {
  await traffic.open(example({ phase: "failed", blank: true }));
  await page.evaluate(() => { window.launchError = "Счётчик ещё завершает работу."; });
  await page.getByRole("button", { name: "Проверить снова" }).click();
  const message = page.getByRole("alert").filter({ hasText: "ещё завершает работу" });
  await expect(message).toBeVisible();
  const previous = await page.evaluate(() => window.calls.length);
  await expect.poll(() => page.evaluate(() => window.calls.length)).toBeGreaterThan(previous);
  await expect(message).toBeVisible();
  await page.evaluate(() => { window.launchError = null; });
  await page.getByRole("button", { name: "Проверить снова" }).click();
  await expect(traffic.status).toHaveText("Учёт активен");
  await expect(message).toBeHidden();
});

test("explains the fallback when a Linux desktop cannot create a tray", async ({ traffic }) => {
  const data = example({ platform: "linux" });
  data.trayAvailable = false;
  await traffic.open(data);
  await traffic.settings.click();
  await expect(traffic.dialog).toContainText("Для фоновой работы сверните окно");
});

test("macOS explains how to return to the window after closing it", async ({ traffic }) => {
  await traffic.open(example({ platform: "macos" }));
  await traffic.settings.click();
  await expect(traffic.dialog).toContainText("Dock");
  await expect(traffic.dialog).toContainText("⌘Tab");
  await expect(traffic.dialog).toContainText("строке меню");
});

test("does not promise menu bar access when the Mac tray is unavailable", async ({ traffic }) => {
  const data = example({ platform: "macos" });
  data.trayAvailable = false;
  await traffic.open(data);
  await traffic.settings.click();
  await expect(traffic.dialog).toContainText("При закрытии подсчёт остановится");
  await expect(traffic.dialog).not.toContainText("строке меню");
});
