import { expect, test as base } from "@playwright/test";
import { example, TrafficWindow } from "./pages/traffic.js";

const test = base.extend({
  traffic: async ({ page }, use) => {
    await use(new TrafficWindow(page));
  },
});

test("sorts application traffic, keeps the selection across periods and live updates", async ({ page, traffic }, info) => {
  const data = example({ platform: "windows" });
  data.summary.today.applications = {
    "chrome.exe": { russia: 1_850_000_000, abroad: 2_700_000_000, unknown: 0 },
    "Telegram.exe": { russia: 2_760_000_000, abroad: 310_000_000, unknown: 0 },
    "steam.exe": { russia: 650_000_000, abroad: 780_000_000, unknown: 0 },
    "OneDrive.exe": { russia: 170_000_000, abroad: 440_000_000, unknown: 8_000_000 },
    "svchost.exe": { russia: 255_000_000, abroad: 55_000_000, unknown: 0 },
  };
  data.summary.week.applications = { "weekly.exe": data.summary.week.total };
  await traffic.open(data);
  await traffic.tab("Приложения").click();
  const table = page.getByRole("table", { name: "Трафик по приложениям" });
  const rows = table.locator("tbody tr");
  await expect(rows).toHaveCount(6);
  await expect(rows.first()).toContainText("chrome.exe");
  await expect(rows.first().getByRole("cell")).toHaveText(["1,85 ГБ", "2,7 ГБ", "0 Б", "4,55 ГБ"]);
  await expect(rows.last()).toContainText("Не определено");
  await expect(table.locator("tfoot")).toContainText("10,01 ГБ");
  await page.screenshot({ path: info.outputPath("applications.png"), fullPage: true });
  await table.getByRole("button", { name: "Всего", exact: true }).click();
  await expect(rows.first()).toContainText("Не определено");
  const russia = table.getByRole("button", { name: "Россия", exact: true });
  await russia.click();
  await expect(rows.first()).toContainText("Telegram.exe");
  await russia.click();
  await expect(rows.first()).toContainText("Не определено");
  await table.getByRole("button", { name: "Без страны", exact: true }).click();
  await expect(rows.first()).toContainText("OneDrive.exe");
  await table.getByRole("button", { name: "За рубежом", exact: true }).click();
  await expect(rows.first()).toContainText("chrome.exe");
  await traffic.tab("Неделя").click();
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("weekly.exe");
  await page.evaluate(() => {
    const week = window.meterData.summary.week;
    week.applications["new.exe"] = { russia: 0, abroad: 20_000_000_000, unknown: 0 };
    week.total = { ...week.total, abroad: week.total.abroad + 20_000_000_000 };
  });
  await expect(rows.first()).toContainText("new.exe");
  await expect(table.locator('[aria-sort="descending"]')).toContainText("За рубежом");
  await traffic.tab("Приложения").press("ArrowLeft");
  await expect(traffic.tab("Неделя")).toHaveAttribute("aria-selected", "true");
  await expect(traffic.regionTable).toBeVisible();
});

test("keeps long program names, large numbers and scroll inside the minimum window", async ({ page, traffic }, info) => {
  await page.setViewportSize({ width: 520, height: 540 });
  await page.emulateMedia({ colorScheme: "dark" });
  const data = example();
  const values = { russia: 123_450_000, abroad: 222_220_000, unknown: 111_110_000 };
  data.summary.today.applications = Object.fromEntries(Array.from({ length: 16 }, (_, i) =>
    [`<demo> Very long application name ${i}.exe`, values]));
  data.summary.today.total = { russia: 2_000_000_000, abroad: 3_600_000_000, unknown: 1_800_000_000 };
  await traffic.open(data);
  await traffic.tab("Приложения").click();
  await expect(page.locator(".app-table tbody tr")).toHaveCount(17);
  await expect(page.locator(".app-name").first()).toContainText("<demo>");
  await expect(page.locator("demo")).toHaveCount(0);
  await page.getByRole("button", { name: "За рубежом", exact: true }).click();
  await page.screenshot({ path: info.outputPath("applications-small.png"), fullPage: true });
  const layout = await page.evaluate(() => {
    const list = document.querySelector(".app-scroll");
    return [document.documentElement.scrollWidth, document.documentElement.scrollHeight,
      list.scrollWidth - list.clientWidth, list.scrollHeight > list.clientHeight,
      [...list.querySelectorAll("td, thead th")].every(cell => cell.scrollWidth <= cell.clientWidth)];
  });
  expect(layout).toEqual([520, 540, 0, true, true]);
});

test("distinguishes past traffic without names, an empty period and missing access", async ({ page, traffic }) => {
  const data = example({ blank: true, phase: "permission" });
  data.summary.month = example().summary.month;
  await traffic.open(data);
  await traffic.tab("Приложения").click();
  await expect(page.getByText("Список появится после запуска счётчика")).toBeVisible();
  await traffic.tab("Месяц").click();
  await expect(page.locator(".app-table tbody tr")).toHaveCount(1);
  await expect(page.locator(".app-table tbody")).toContainText("129,62 ГБ");
  const unassigned = page.locator(".app-table .unassigned .app-name");
  await expect(unassigned).toHaveText("Не определено");
  await expect(unassigned).not.toHaveAttribute("title");
  await expect(page.locator("#applications > p")).toHaveCount(0);
  await page.getByRole("button", { name: "Разрешить" }).click();
  await traffic.tab("Сегодня").click();
  await expect(page.locator("#apps-empty")).toHaveText("За этот период трафик не зарегистрирован");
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
