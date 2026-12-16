export const regions = [
  { id: "russia", name: "Россия" },
  { id: "abroad", name: "За рубежом" },
  { id: "unknown", name: "Не определено" },
];

const units = ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];
const decimal = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 2 });
const percent = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 1 });
const monthDay = new Intl.DateTimeFormat("ru-RU", { day: "numeric", month: "long" });
const weekday = new Intl.DateTimeFormat("ru-RU", { weekday: "short" });

export function sum(traffic) {
  return traffic.russia + traffic.abroad + traffic.unknown;
}

// Older history and connections without a known owner still count towards
// each regional total. They are separate from an unknown IP country.
export function applicationRows({ total, applications = {} }, column, descending) {
  const remainder = { ...total };
  const rows = Object.entries(applications).map(([name, traffic]) => {
    for (const { id } of regions) remainder[id] -= traffic[id];
    return { name, ...traffic, total: sum(traffic) };
  });
  if (sum(remainder) > 0) rows.push({ name: null, ...remainder, total: sum(remainder) });
  const direction = descending ? -1 : 1;
  return rows.sort((a, b) => direction * (a[column] - b[column])
    || b.total - a.total || (a.name ?? "").localeCompare(b.name ?? "", "ru"));
}

export function formatBytes(bytes) {
  let unit = 0;
  let amount = bytes;
  while (amount >= 999.995 && unit < units.length - 1) {
    amount /= 1000;
    unit += 1;
  }
  return `${decimal.format(amount)} ${units[unit]}`;
}

export function formatShares(traffic) {
  const total = sum(traffic);
  if (!total) return { russia: "—", abroad: "—", unknown: "—" };

  // Distribute leftover tenths by largest remainder, so a rounded chart
  // still adds up to 100%. Small positive values must never look like zero.
  const shares = regions.map(({ id }) => {
    const exact = traffic[id] * 1000 / total;
    const tenths = Math.floor(exact);
    return { id, tenths, remainder: exact - tenths };
  });
  const allocated = shares.reduce((amount, share) => amount + share.tenths, 0);
  shares.sort((first, second) => second.remainder - first.remainder);
  const labels = {};
  for (const [index, share] of shares.entries()) {
    const tenths = share.tenths + (index < 1000 - allocated ? 1 : 0);
    const bytes = traffic[share.id];
    if (tenths === 0 && bytes > 0) labels[share.id] = "<0,1%";
    else if (tenths === 1000 && bytes < total) labels[share.id] = ">99,9%";
    else labels[share.id] = `${percent.format(tenths / 10)}%`;
  }
  return labels;
}

function localDay(isoDate, offset = 0) {
  // Native data already uses the user's calendar. Parsing a bare YYYY-MM-DD
  // as a UTC instant would shift bars by one day west of UTC.
  const [year, month, day] = isoDate.slice(0, 10).split("-").map(Number);
  return new Date(year, month - 1, day + offset, 12);
}

export function dateRange(startDate, now) {
  const start = localDay(startDate);
  const end = localDay(now);
  const endText = `${monthDay.format(end)} ${end.getFullYear()}`;
  if (start.getTime() === end.getTime()) return endText;
  if (start.getFullYear() !== end.getFullYear()) {
    return `${monthDay.format(start)} ${start.getFullYear()} – ${endText}`;
  }
  if (start.getMonth() !== end.getMonth()) return `${monthDay.format(start)} – ${endText}`;
  return `${start.getDate()}–${endText}`;
}

export function barLabel(period, startDate, index, full = false) {
  if (period === "today") {
    const hour = String(index).padStart(2, "0");
    return full ? `${hour}:00 – ${hour}:59` : `${hour}:00`;
  }
  const date = localDay(startDate, index);
  if (full) return monthDay.format(date);
  if (period === "week") {
    const day = weekday.format(date);
    return day[0].toUpperCase() + day.slice(1);
  }
  return String(date.getDate());
}

export function scaleMaximum(value) {
  if (value <= 0) return 0;
  const base = 10 ** Math.floor(Math.log10(value));
  const step = [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(number => number * base >= value);
  return step * base;
}
