import { barLabel, formatBytes, formatShares, regions, scaleMaximum, sum } from "./format.js";

const segments = document.getElementById("segments");
const columns = document.getElementById("columns");
const labels = document.getElementById("labels");
const scale = document.getElementById("scale");
const tooltip = document.getElementById("tooltip");
const empty = document.getElementById("empty");
const chart = document.getElementById("chart");

export function renderDistribution(traffic, unavailable) {
  const total = sum(traffic);
  const shares = formatShares(traffic);
  const totalLabel = document.getElementById("total");
  totalLabel.textContent = unavailable ? "—" : formatBytes(total);
  totalLabel.title = unavailable ? "" : `${total.toLocaleString("ru-RU")} байт`;
  totalLabel.classList.toggle("long", totalLabel.textContent.length > 8);

  const activeRegions = regions.filter(region => traffic[region.id] > 0).length;
  let offset = 0;
  segments.replaceChildren();
  for (const { id } of regions) {
    const bytes = traffic[id];
    const row = document.getElementById(`row-${id}`);
    row.querySelector(".amount").textContent = unavailable ? "—" : formatBytes(bytes);
    row.querySelector(".amount").title = unavailable ? "" : `${bytes.toLocaleString("ru-RU")} байт`;
    row.querySelector(".share").textContent = shares[id];

    if (!bytes) continue;
    const share = bytes / total * 100;
    const gap = activeRegions > 1 ? Math.min(0.7, share * 0.2) : 0;
    const arc = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    arc.setAttribute("class", id);
    arc.setAttribute("cx", "90");
    arc.setAttribute("cy", "90");
    arc.setAttribute("r", "78");
    arc.setAttribute("pathLength", "100");
    arc.setAttribute("stroke-dasharray", `${share - gap} 100`);
    arc.setAttribute("stroke-dashoffset", String(-offset - gap / 2));
    segments.append(arc);
    offset += share;
  }
}

let currentPeriod;
let currentData;
let activeIndex = -1;

function hideTooltip() {
  if (activeIndex >= 0) columns.children[activeIndex]?.classList.remove("active");
  activeIndex = -1;
  tooltip.hidden = true;
}

function showTooltip(index) {
  hideTooltip();
  const column = columns.children[index];
  if (!column || column.disabled) return;

  activeIndex = index;
  column.classList.add("active");
  const values = currentData.bars[index];
  const title = document.createElement("strong");
  title.textContent = barLabel(currentPeriod, currentData.start, index, true);
  tooltip.replaceChildren(title);
  for (const region of regions) {
    const line = document.createElement("div");
    const name = document.createElement("span");
    const amount = document.createElement("span");
    name.textContent = region.name;
    amount.textContent = formatBytes(values[region.id]);
    line.append(name, amount);
    tooltip.append(line);
  }
  tooltip.hidden = false;
  const center = columns.offsetLeft + column.offsetLeft + column.offsetWidth / 2;
  const left = Math.max(0, Math.min(center - tooltip.offsetWidth / 2, chart.clientWidth - tooltip.offsetWidth));
  tooltip.style.left = `${left}px`;
}

function createColumns(period, data) {
  hideTooltip();
  columns.replaceChildren();
  labels.replaceChildren();
  columns.dataset.period = period;
  const interval = { today: 4, week: 1, month: 5 }[period];

  data.bars.forEach((_, index) => {
    const column = document.createElement("button");
    column.type = "button";
    column.className = "column";
    column.addEventListener("pointerenter", () => showTooltip(index));
    column.addEventListener("focus", () => showTooltip(index));
    column.addEventListener("click", () => showTooltip(index));
    column.addEventListener("blur", hideTooltip);
    column.addEventListener("keydown", event => {
      if (event.key === "Escape") hideTooltip();
      if (event.key === "ArrowRight") column.nextElementSibling?.focus();
      if (event.key === "ArrowLeft") column.previousElementSibling?.focus();
    });
    const stack = document.createElement("span");
    stack.className = "stack";
    for (const region of regions) {
      const part = document.createElement("span");
      part.className = region.id;
      stack.append(part);
    }
    column.append(stack);
    columns.append(column);

    const label = document.createElement("span");
    if (index % interval === 0) label.textContent = barLabel(period, data.start, index);
    labels.append(label);
  });
}

columns.addEventListener("pointerleave", hideTooltip);

export function renderChart(period, data, now, unavailable) {
  if (currentPeriod !== period || currentData?.start !== data.start) {
    createColumns(period, data);
  }
  currentPeriod = period;
  currentData = data;
  const peak = scaleMaximum(Math.max(...data.bars.map(sum)));
  const active = period === "today"
    ? Number(now.slice(11, 13))
    : Math.round((Date.parse(now.slice(0, 10)) - Date.parse(data.start)) / 86400000);

  document.getElementById("activity-heading").textContent = period === "today"
    ? "Трафик по часам" : "Трафик по дням";
  empty.hidden = peak > 0;
  empty.textContent = unavailable
    ? "График появится после запуска счётчика"
    : "За этот период трафик не зарегистрирован";
  scale.replaceChildren();
  for (const fraction of [1, 2 / 3, 1 / 3, 0]) {
    const line = document.createElement("span");
    if (peak) line.textContent = fraction ? formatBytes(Math.round(peak * fraction)) : "0";
    scale.append(line);
  }

  data.bars.forEach((traffic, index) => {
    const total = sum(traffic);
    const column = columns.children[index];
    const stack = column.firstElementChild;
    const name = barLabel(period, data.start, index, true);
    const amounts = regions.map(region => `${region.name} ${formatBytes(traffic[region.id])}`);
    column.setAttribute("aria-label", `${name}. ${amounts.join(", ")}`);
    column.disabled = !peak || index > active;
    column.tabIndex = index === active ? 0 : -1;
    labels.children[index].classList.toggle("future", index > active);
    stack.hidden = !total;
    stack.style.height = total ? `${100 * total / peak}%` : "0";
    regions.forEach((region, part) => {
      const block = stack.children[part];
      block.style.height = total ? `${100 * traffic[region.id] / total}%` : "0";
    });
  });
  if (activeIndex >= 0) showTooltip(activeIndex);
}
