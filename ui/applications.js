import { applicationRows, formatBytes, regions, sum } from "./format.js";

const table = document.querySelector(".app-table");
const scroll = document.querySelector(".app-scroll");
const empty = document.getElementById("apps-empty");
const buttons = table.querySelectorAll("[data-sort]");
let column = "total";
let descending = true;
let current;
let lastKey;

function trafficRow(data, maximum) {
  const row = document.createElement("tr");
  const label = document.createElement("th");
  label.scope = "row";
  row.append(label);
  if (maximum) {
    const name = document.createElement("span");
    name.className = "app-name";
    name.textContent = data.name ?? "Не определено";
    if (data.name === null) row.className = "unassigned";
    else name.title = data.name;
    const bar = document.createElement("span");
    bar.className = "app-bar";
    bar.setAttribute("aria-hidden", "true");
    for (const { id } of regions) {
      const segment = document.createElement("span");
      segment.className = id;
      segment.style.width = `${100 * data[id] / maximum}%`;
      bar.append(segment);
    }
    label.append(name, bar);
  } else {
    label.textContent = "Итого";
  }
  for (const bytes of [data.russia, data.abroad, data.unknown, data.total]) {
    const cell = row.insertCell();
    cell.textContent = formatBytes(bytes);
    cell.title = `${bytes.toLocaleString("ru-RU")} байт`;
  }
  return row;
}

function draw() {
  const { period, unavailable } = current;
  const rows = applicationRows(period, column, descending);
  const maximum = rows.reduce((max, row) => Math.max(max, row.total), 0);
  const body = document.createDocumentFragment();
  for (const row of rows) body.append(trafficRow(row, maximum));
  table.tBodies[0].replaceChildren(body);
  table.tFoot.replaceChildren();
  if (rows.length) {
    table.tFoot.append(trafficRow({ ...period.total, total: sum(period.total) }));
  }
  empty.hidden = rows.length > 0;
  empty.textContent = unavailable
    ? "Список появится после запуска счётчика"
    : "За этот период трафик не зарегистрирован";
}

export function renderApplications(selection, period, unavailable) {
  const key = JSON.stringify([selection, period.start, period.total, period.applications, unavailable]);
  if (lastKey === key) return;
  if (current?.selection !== selection || current.period.start !== period.start) scroll.scrollTop = 0;
  current = { selection, period, unavailable };
  lastKey = key;
  draw();
}

for (const button of buttons) {
  button.addEventListener("click", () => {
    descending = column !== button.dataset.sort || !descending;
    column = button.dataset.sort;
    table.querySelector("[aria-sort]").removeAttribute("aria-sort");
    button.parentElement.setAttribute("aria-sort", descending ? "descending" : "ascending");
    scroll.scrollTop = 0;
    if (current) draw();
  });
}
