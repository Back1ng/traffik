import test from "node:test";
import assert from "node:assert/strict";
import { applicationRows, barLabel, dateRange, formatBytes, formatShares, scaleMaximum, sum } from "../ui/format.js";

test("application sorting uses bytes and unassigned traffic reconciles every country", () => {
  const total = { russia: 1200, abroad: 3000, unknown: 30 };
  const applications = {
    "А": { russia: 1000, abroad: 0, unknown: 10 },
    "Б": { russia: 0, abroad: 2000, unknown: 0 },
  };
  const rows = applicationRows({ total, applications }, "total", true);
  assert.deepEqual(rows.map(row => row.name), ["Б", null, "А"]);
  assert.deepEqual(rows[1], { name: null, russia: 200, abroad: 1000, unknown: 20, total: 1220 });
  assert.equal(applicationRows({ total, applications }, "russia", true)[0].name, "А");
  assert.equal(applicationRows({ total, applications }, "unknown", false)[0].name, "Б");
  assert.deepEqual(applicationRows({ total }, "total", true), [{ name: null, ...total, total: 4230 }]);
  assert.equal(applicationRows({ total, applications: { browser: total } }, "total", true).length, 1);
  assert.deepEqual(applicationRows({ total: { russia: 0, abroad: 0, unknown: 0 } }, "total", true), []);
});

test("byte labels use decimal units and never show a rounded 1000 MB", () => {
  assert.equal(formatBytes(0), "0 Б");
  assert.equal(formatBytes(999), "999 Б");
  assert.equal(formatBytes(1_004), "1 КБ");
  assert.equal(formatBytes(1_250_000), "1,25 МБ");
  assert.equal(formatBytes(999_999_999), "1 ГБ");
  assert.equal(formatBytes(2_500_000_000_000), "2,5 ТБ");
});

test("percentages include unknown traffic and preserve small positive shares", () => {
  const traffic = { russia: 100, abroad: 200, unknown: 100 };
  assert.equal(sum(traffic), 400);
  assert.equal(formatShares(traffic).russia, "25%");
  const tiny = formatShares({ russia: 1, abroad: 999_999, unknown: 0 });
  assert.deepEqual(tiny, { russia: "<0,1%", abroad: ">99,9%", unknown: "0%" });
  assert.equal(formatShares({ russia: 0, abroad: 0, unknown: 0 }).russia, "—");
});

test("displayed tenths add up to 100 even when three shares round upward", () => {
  const shares = formatShares({ russia: 5700, abroad: 4300, unknown: 8 });
  assert.deepEqual(shares, { russia: "56,9%", abroad: "43%", unknown: "0,1%" });
  const equal = formatShares({ russia: 1, abroad: 1, unknown: 1 });
  assert.deepEqual(equal, { russia: "33,4%", abroad: "33,3%", unknown: "33,3%" });
});

test("calendar captions survive year changes, leap day and time zones", () => {
  assert.equal(dateRange("2026-12-16", "2026-12-16T23:59:59"), "16 декабря 2026");
  assert.equal(dateRange("2026-12-14", "2026-12-16T23:59:59"), "14–16 декабря 2026");
  assert.equal(dateRange("2025-12-29", "2026-01-02T00:01:00"), "29 декабря 2025 – 2 января 2026");
  assert.equal(dateRange("2024-02-26", "2024-03-01"), "26 февраля – 1 марта 2024");
  assert.equal(barLabel("month", "2024-02-01", 28, true), "29 февраля");
  assert.equal(barLabel("week", "2025-12-29", 4), "Пт");
  assert.equal(barLabel("today", "2025-12-29", 0), "00:00");
});

test("the scale never clips a bar and allows an empty period", () => {
  assert.equal(scaleMaximum(0), 0);
  for (const value of [1, 53, 1000, 1_273_412, 99_999_999_999]) {
    assert.ok(scaleMaximum(value) >= value);
    assert.ok(scaleMaximum(value) < 2 * value);
  }
});
