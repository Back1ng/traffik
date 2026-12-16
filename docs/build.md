# Сборка Traffik

Для работы с проектом на другом компьютере скопируйте репозиторий и установите зависимости своей платформы. Файлы из папок `target`, `dist` и `node_modules` переносить не нужно.

```sh
git clone https://github.com/Back1ng/traffik.git
cd traffik
```

## Инструменты

Нужны Rust stable с Cargo (от 1.94), Node.js 22 или новее, npm и [системные зависимости Tauri 2](https://v2.tauri.app/start/prerequisites/). Выполняйте команды из корня проекта. Файлы `Cargo.lock` и `package-lock.json` фиксируют версии зависимостей. Интерфейс из папки `ui` встраивается при компиляции.

Если у вас уже запущен Traffik, выберите «Завершить Traffik» в меню значка перед запуском новой копии или перезаписью её файлов. Закрытие окна оставляет приложение в фоне.

### macOS

Понадобятся Xcode Command Line Tools и системная libpcap. Если инструменты разработчика ещё не установлены, выполните `xcode-select --install`. Для универсальной сборки нужны обе цели Rust.

```sh
rustup target add x86_64-apple-darwin aarch64-apple-darwin
npm ci
npm run build -- --universal
```

Результат находится в `dist/Traffik.app` и `dist/Traffik-macOS-universal.zip`. Команда `npm run build` собирает приложение для архитектуры текущего Mac. При отсутствии `APPLE_SIGNING_IDENTITY` используется локальная подпись ad hoc. Для автозапуска переместите приложение в постоянную папку до включения этой настройки.

### Windows x64

Установите средства сборки Visual Studio с компонентами C++ и Windows SDK, Rust для MSVC, [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) и [Npcap](https://npcap.com/#download). Для компоновки отдельного счётчика также нужен [Npcap SDK](https://npcap.com/dist/npcap-sdk-1.17.zip). Укажите каталог, в котором лежит `wpcap.lib`. Для SDK 1.17 контрольная сумма архива SHA-256 равна `ab7e1a6cb8d07427e0071ec11be380bd9d2bb19ae6ab3f5ede0698c301638258`.

Пример для PowerShell при распаковке SDK в `C:\Tools\npcap-sdk`.

```powershell
$env:LIBPCAP_LIBDIR = "C:\Tools\npcap-sdk\Lib\x64"
$env:LIBPCAP_VER = "1.10.0"
$env:PATH = "$env:SystemRoot\System32\Npcap;$env:PATH"
npm ci
npm run build
```

Сборка создаёт установщик NSIS в `dist`. Драйвер Npcap устанавливается отдельно. В поставку входят [лицензия](../data/webview2/LICENSE.txt) и [уведомления](../data/webview2/NOTICE.txt) Microsoft для загрузчика WebView2.

### Debian и Ubuntu

Для сборки нужна настольная система с WebKitGTK 4.1. Пакеты для Debian 12 можно установить так.

```sh
sudo apt update
sudo apt install build-essential pkg-config curl file libssl-dev libwebkit2gtk-4.1-dev \
    libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libpcap-dev pkexec
npm ci
npm run build
```

Результат — пакет `.deb` в `dist`. В другом дистрибутиве установите эквивалентные библиотеки и запускайте программу через `npm start` или соберите исполняемые файлы командой `cargo build --locked --workspace --release`. В последнем случае `target/release/traffik` и `target/release/traffik-meter` должны оставаться в одной папке.

## Разработка и проверка

```sh
npm ci
npm start
```

Команда `npm start` собирает оба процесса. После изменения интерфейса или кода Rust завершите приложение и запустите команду ещё раз. Запускать весь интерфейс от имени администратора не требуется.

Для проверки кода и интерфейса выполните следующие команды из корня проекта.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
npm test
python3 -m unittest discover -s tests
npx playwright install chromium webkit
npm run test:ui
```

Тесты на Rust проверяют разбор пакетов, классификацию IP, обработку ошибок, границы периодов и SQLite. Тесты Node.js проверяют представление данных. Python 3 нужен для проверок и обновления индекса стран. Playwright открывает те же HTML, CSS и JavaScript в двух движках и подменяет только обмен с командами Tauri. Системные права и подключение к реальной сети этим тестам не нужны.

### База IP-адресов

Для работы достаточно файлов в `data`. Обновление выполняется вручную перед новой сборкой. Сверьте месяц и SHA-1 распакованного CSV на странице [DB-IP Country Lite](https://db-ip.com/db/download/ip-to-country-lite). Для включённого выпуска команда выглядит так.

```sh
python3 scripts/prepare_geo.py 2026-12 54e57bdfda449e0be2dc91c3331e1a6aa6f5d7ac
```

Для уже скачанного файла добавьте `--file путь/к/файлу.csv.gz`. Скрипт проверит контрольную сумму и непрерывность диапазонов IPv4 и IPv6, затем обновит `data/countries.csv.gz` и `data/edition.txt`. Запустите тесты и пересоберите приложение. Новая версия влияет только на будущие измерения, поскольку история не содержит адресов.

### Устройство проекта

- `meter/src` содержит отдельный процесс с libpcap или Npcap. Он читает заголовки пакетов на физических адаптерах и определяет страну внешнего адреса. По таблицам соединений Windows, файлам `/proc` в Linux или системной библиотеке libproc в macOS счётчик связывает трафик TCP и UDP с именем программы. Окно получает общие суммы и разбивку по программам за каждую секунду, статус и диагностику. Потеря канала с основным процессом останавливает счётчик.
- `src-tauri/src` отвечает за окно, трей, единственный экземпляр программы, запуск счётчика, SQLite и календарные сводки. Запрос повышенных прав на macOS и Linux выполняется только по кнопке в окне.
- `ui` рисует таблицу, диаграмму и график. Интерфейс запрашивает сводку раз в секунду, пока страница видима.
- `scripts/build.mjs` сначала собирает отдельный счётчик, затем добавляет его и уведомления о зависимостях в пакет Tauri. При универсальной сборке обе программы содержат обе архитектуры.
