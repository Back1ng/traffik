import { dateRange, sum } from "./format.js";
import { renderChart, renderDistribution } from "./chart.js";
import { renderApplications } from "./applications.js";

const element = id => document.getElementById(id);
const settings = element("settings");
const autostart = element("autostart");
const phaseLabels = {
  starting: "Подключение",
  authorizing: "Запрос доступа",
  running: "Учёт активен",
  offline: "Нет подключения",
  permission: "Нужен доступ",
  missingDriver: "Нужен Npcap",
  failed: "Учёт остановлен",
};

let selectedPeriod = "today";
let snapshot;
let refreshing = false;
let actionInProgress = false;
let actionError;
let lastChartKey;

async function invoke(command, args) {
  if (!window.__TAURI__?.core?.invoke) {
    throw new Error("Откройте приложение Traffik, чтобы подключиться к системному счётчику.");
  }
  return window.__TAURI__.core.invoke(command, args);
}

function showError(message, output = element("error")) {
  const text = message ? String(message) : "";
  if (output.textContent !== text) output.textContent = text;
  output.hidden = !message;
}

function updateText(id, text) {
  const output = element(id);
  if (output.textContent !== text) output.textContent = text;
}

function renderNotice(status, platform) {
  let title;
  let text;
  let action;
  const windows = platform === "windows";

  switch (status.phase) {
    case "permission":
      title = status.interfaces.length ? "Часть адаптеров недоступна" : "Разрешите подсчёт трафика";
      if (windows) {
        text = "Проверьте доступ к Npcap и подтвердите системный запрос при запуске счётчика.";
      } else {
        text = status.authorizationError || "Системе нужно разрешение на чтение сетевых заголовков. Оно действует до выхода из Traffik.";
        action = "Разрешить";
      }
      break;
    case "missingDriver":
      title = "Установите драйвер Npcap";
      text = "Он нужен для системного учёта в Windows. После установки нажмите «Проверить снова».";
      action = "Скачать Npcap";
      break;
    case "authorizing":
      title = "Подтвердите доступ в системном окне";
      text = "Если отмените запрос, подсчёт останется выключенным.";
      break;
    case "failed":
      title = "Не удалось запустить подсчёт";
      text = status.errors[0] || "Проверьте подключение и повторите попытку.";
      break;
    case "offline":
      title = "Нет активного сетевого адаптера";
      text = "Подсчёт начнётся автоматически, когда появится подключение.";
      break;
    case "running":
      if (status.errors.length || status.dropped) {
        title = "Расход может быть занижен";
        text = "Часть пакетов или адаптеров недоступна. Подробности есть в настройках.";
      }
      break;
  }

  element("access").hidden = !title;
  updateText("notice-title", title ?? "");
  updateText("notice-text", text ?? "");
  element("action").hidden = !action;
  updateText("action", action ?? "");
  element("action").disabled = actionInProgress;
  element("retry").hidden = !["permission", "missingDriver", "failed"].includes(status.phase);
  element("retry").disabled = actionInProgress;
}

function render() {
  if (!snapshot) return;
  const { summary, status, platform, edition } = snapshot;
  const period = summary[selectedPeriod];
  const unavailable = sum(period.total) === 0 && !status.interfaces.length;
  const adapters = status.interfaces.join(", ");
  const problems = [...status.errors];

  updateText("status", phaseLabels[status.phase]);
  element("status").dataset.phase = status.phase;
  const adapterLabel = status.interfaces.length === 1 ? "Адаптер" : "Адаптеры";
  updateText("interfaces", adapters ? `${adapterLabel} · ${adapters}` : "Нет активных адаптеров");
  element("interfaces").title = adapters;
  updateText("updated", status.interfaces.length
    ? `Обновлено в ${summary.now.slice(11, 19)}` : "Локальная статистика");
  updateText("devices", adapters || "Нет доступных адаптеров");
  updateText("edition", edition);
  let backgroundHelp = "При закрытии окна подсчёт продолжится в фоне.";
  if (!snapshot.trayAvailable) {
    backgroundHelp = "Значок в трее недоступен. Для фоновой работы сверните окно. При закрытии подсчёт остановится.";
  } else if (platform === "macos") {
    backgroundHelp = "Пока окно открыто, Traffik виден в Dock и ⌘Tab. После закрытия подсчёт продолжится. Чтобы вернуться, нажмите на стрелки в строке меню.";
  }
  updateText("background-help", backgroundHelp);
  if (status.dropped) problems.push(`Пропущено пакетов за этот запуск — ${status.dropped}`);
  showError(problems.join("\n"), element("diagnostics"));
  const error = [status.storageError, actionError].filter(Boolean).join(" ");
  showError(error);
  renderNotice(status, platform);
  const layout = document.querySelector("main");
  layout.classList.toggle("has-notice", !element("access").hidden || !!error);
  layout.classList.toggle("no-data", unavailable);
  updateText("period-date", dateRange(period.start, summary.now));

  if (!element("applications").hidden) {
    renderApplications(selectedPeriod, period, unavailable);
    return;
  }
  const key = JSON.stringify([selectedPeriod, period.start, period.bars, period.total, unavailable, summary.now.slice(0, 13)]);
  if (key !== lastChartKey) {
    renderDistribution(period.total, unavailable);
    renderChart(selectedPeriod, period, summary.now, unavailable);
    lastChartKey = key;
  }
}

async function refresh() {
  if (refreshing || document.hidden) return;
  refreshing = true;
  try {
    const next = await invoke("snapshot");
    if (next.status.phase !== snapshot?.status.phase) actionError = undefined;
    snapshot = next;
    render();
  } catch (error) {
    element("status").textContent = "Нет данных";
    element("status").dataset.phase = "failed";
    showError(error);
  } finally {
    refreshing = false;
  }
}

function bindTabs(selector, onSelect) {
  const tabs = [...document.querySelectorAll(`${selector} [role="tab"]`)];
  function select(tab) {
    for (const item of tabs) {
      item.setAttribute("aria-selected", String(item === tab));
      item.tabIndex = item === tab ? 0 : -1;
    }
    onSelect(tab);
    render();
  }
  for (const [index, tab] of tabs.entries()) {
    tab.addEventListener("click", () => select(tab));
    tab.addEventListener("keydown", event => {
      const navigation = {
        ArrowLeft: (index + tabs.length - 1) % tabs.length,
        ArrowRight: (index + 1) % tabs.length,
        Home: 0,
        End: tabs.length - 1,
      };
      if (!Object.hasOwn(navigation, event.key)) return;
      event.preventDefault();
      const target = tabs[navigation[event.key]];
      target.focus();
      select(target);
    });
  }
}

bindTabs(".periods", tab => {
  selectedPeriod = tab.id;
  element("statistics").setAttribute("aria-labelledby", selectedPeriod);
});

bindTabs(".views", tab => {
  element("overview").hidden = tab.id !== "overview-tab";
  element("applications").hidden = tab.id !== "applications-tab";
});

async function startMeter(elevated) {
  if (actionInProgress) return;
  actionError = undefined;
  actionInProgress = true;
  element("action").disabled = true;
  element("retry").disabled = true;
  try {
    await invoke("start_meter", { elevated });
    await refresh();
  } catch (error) {
    actionError = String(error);
    render();
  } finally {
    actionInProgress = false;
    element("action").disabled = false;
    element("retry").disabled = false;
  }
}

element("retry").addEventListener("click", () => startMeter(false));
element("action").addEventListener("click", async () => {
  if (snapshot?.status.phase === "missingDriver") {
    actionError = undefined;
    try {
      await invoke("open_reference", { name: "npcap" });
    } catch (error) {
      actionError = String(error);
      render();
    }
    return;
  }
  if (snapshot?.status.phase === "permission") await startMeter(true);
});

element("settings-button").addEventListener("click", async () => {
  settings.showModal();
  autostart.disabled = true;
  showError("", element("settings-error"));
  try {
    autostart.checked = await invoke("autostart");
    autostart.disabled = false;
  } catch (error) {
    showError(`Не удалось проверить автозапуск. ${error}`, element("settings-error"));
  }
});

autostart.addEventListener("change", async () => {
  autostart.disabled = true;
  showError("", element("settings-error"));
  try {
    autostart.checked = await invoke("set_autostart", { enabled: autostart.checked });
  } catch (error) {
    autostart.checked = !autostart.checked;
    showError(`Не удалось изменить автозапуск. ${error}`, element("settings-error"));
  } finally {
    autostart.disabled = false;
  }
});

for (const link of document.querySelectorAll("[data-reference]")) {
  link.addEventListener("click", async event => {
    event.preventDefault();
    try {
      await invoke("open_reference", { name: link.dataset.reference });
    } catch (error) {
      showError(error, element("settings-error"));
    }
  });
}

element("done").addEventListener("click", () => settings.close());
element("close-settings").addEventListener("click", () => settings.close());
element("quit").addEventListener("click", () => invoke("quit").catch(error => {
  showError(error, element("settings-error"));
}));

document.addEventListener("visibilitychange", refresh);
window.addEventListener("focus", refresh);
window.setInterval(refresh, 1000);
refresh();
