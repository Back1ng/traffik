import { fileURLToPath } from "node:url";

export class TrafficWindow {
  constructor(page) {
    this.page = page;
    this.status = page.getByRole("status");
    this.settings = page.getByRole("button", { name: "Настройки", exact: true });
    this.dialog = page.getByRole("dialog", { name: "Настройки" });
    this.autostart = page.getByRole("switch", { name: "Запускать при входе в систему" });
    this.regionTable = page.getByRole("table", { name: "Трафик по стране IP-адреса" });
  }

  tab(name) {
    return this.page.getByRole("tab", { name, exact: true });
  }

  async open(snapshot) {
    const files = ["index.html", "style.css", "app.js", "format.js", "chart.js", "applications.js", "traffik.svg"];
    await this.page.route("**/*", route => {
      const url = new URL(route.request().url());
      const file = url.pathname.slice(1);
      if (url.origin !== "http://traffik.test" || !files.includes(file)) return route.abort();
      return route.fulfill({ path: fileURLToPath(new URL(`../../ui/${file}`, import.meta.url)) });
    });

    // Replace only the desktop command bridge. The browser renders the same
    // assets and handles the same events as the installed application.
    await this.page.addInitScript(initial => {
      window.calls = [];
      window.meterData = initial;
      window.loginEnabled = false;
      window.__TAURI__ = {
        core: {
          async invoke(name, args) {
            window.calls.push({ name, args });
            switch (name) {
              case "snapshot": return window.meterData;
              case "autostart": return window.loginEnabled;
              case "set_autostart":
                if (window.loginError) throw new Error("Доступ запрещён");
                window.loginEnabled = args.enabled;
                return window.loginEnabled;
              case "start_meter":
                if (window.launchError) throw new Error(window.launchError);
                window.meterData.status.phase = "running";
                window.meterData.status.interfaces = ["en0"];
                window.meterData.status.errors = [];
                break;
              case "open_reference":
              case "quit":
                break;
              default:
                throw new Error(`Unexpected command ${name}`);
            }
          },
        },
      };
    }, snapshot);
    await this.page.goto("http://traffik.test/index.html");
  }

  async commands() {
    return this.page.evaluate(() => window.calls.filter(call => call.name !== "snapshot"));
  }
}

function sample(russia, abroad, unknown = 0) {
  return { russia: russia * 1_000_000, abroad: abroad * 1_000_000, unknown: unknown * 1_000_000 };
}

function period(start, count, values) {
  const bars = Array.from({ length: count }, (_, index) => values[index] || sample(0, 0));
  const total = sample(0, 0);
  for (const bar of bars) {
    total.russia += bar.russia;
    total.abroad += bar.abroad;
    total.unknown += bar.unknown;
  }
  return { start, bars, total };
}

export function example({ phase = "running", platform = "macos", blank = false } = {}) {
  const hours = blank ? [] : [
    sample(100, 60), sample(22, 28), sample(10, 48), sample(25, 25), sample(15, 10),
    sample(11, 24), sample(54, 66), sample(145, 210), sample(360, 230), sample(810, 320),
    sample(480, 342), sample(530, 880), sample(224, 112), sample(346, 98), sample(920, 416),
    sample(685, 338, 8), sample(218, 426), sample(586, 578), sample(161, 89),
  ];
  const today = period("2026-12-16", 24, hours);
  const days = blank ? [] : [sample(1500, 900), sample(4400, 6800, 5), today.total];
  const firstDays = Array.from({ length: 13 }, (_, day) =>
    sample(2100 + day * 1111 % 7300, 1600 + day * 789 % 3100));
  return {
    platform,
    trayAvailable: true,
    edition: "2026-12",
    summary: {
      now: "2026-12-16T18:42:35",
      today,
      week: period("2026-12-14", 7, days),
      month: period("2026-12-01", 31, blank ? [] : [...firstDays, ...days]),
    },
    status: {
      phase, interfaces: phase === "running" ? ["en0"] : [], dropped: 0, storageError: null,
      errors: phase === "permission" ? ["en0 — Permission denied"] : [],
    },
  };
}
