import test from "node:test";
import assert from "node:assert/strict";
import { barLabel, dateRange, formatBytes, formatShares, scaleMaximum, sum } from "../ui/format.js";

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
