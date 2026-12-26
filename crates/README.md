# Crates

Rust libraries that the apps and services build on. A directory here has no
program of its own that a person launches, apart from `config` and `ui`'s
examples. Cargo package names keep the `bingux-` prefix.

| Directory         | Cargo package           | What it holds                                                                                                                                                                                                   |
| ----------------- | ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ui/`             | `bingux-ui`             | The Bingux design system for Freya applications. See `docs/bingux-ui.md`.                                                                                                                                       |
| `config/`         | `bingux-config`         | The declared configuration schema, the TOML store and the `bingux-config` command.                                                                                                                              |
| `calc/`           | `bingux-calc`           | The calculator engine: exact arithmetic, units, rates, history. See `docs/calculator.md`.                                                                                                                       |
| `files/`          | `bingux-files`          | The filesystem model and file chooser logic shared by Files and the chooser.                                                                                                                                    |
| `preview-core/`   | `bingux-preview-core`   | What a file is and which viewer opens it. The host process is `services/preview-host`.                                                                                                                          |
| `search/`         | `bingux-search`         | The search engine: documents, schema and inverted index. The daemon is `services/searchd`.                                                                                                                      |
| `data-usage/`     | `bingux-data-usage`     | The network data usage recorder and reader.                                                                                                                                                                     |
| `system/`         | `bingux-system`         | System backends shared by Settings and the shell: network, VPN, Bluetooth, power, display, brightness, keyboard. See `design/system-services.md`.                                                               |
| `sni/`            | `bingux-sni`            | The system tray: a StatusNotifierWatcher and host, items and dbusmenu menus as plain data.                                                                                                                      |
| `statusd-client/` | `bingux-statusd-client` | The reading side of `bingux-statusd`'s metrics feed: socket worker, record parser, history and the words of the CPU and memory readout. No UI, no compositor: the lock screen and the shell's plugins share it. |
| `weather/`        | `bingux-weather`        | The Open-Meteo client, forecast model, units, moon and cache behind Weather.                                                                                                                                    |
| `text/`           | `bingux-text`           | The text engine: rope, selections, undo, search, encodings and highlighting; no UI. See `docs/text-editor.md`.                                                                                                  |
| `media/`          | `bingux-media`          | The media engine: libmpv playback, the music and film library, MPRIS and scrobbling; no UI.                                                                                                                     |
| `calendar/`       | `bingux-calendar`       | The Calendar model (package `bingux-calendar-core`): events, iCalendar, recurrence, store, reminders.                                                                                                           |
