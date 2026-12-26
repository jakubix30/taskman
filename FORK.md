# Fork Policy & Changes (`jakubix30/taskman`)

This branch (`fork-main`) is a maintained fork of
[`aufkrawall/taskman`](https://github.com/aufkrawall/taskman), based on
`v0.1.47`.

## Why this fork has a different scope from upstream

Upstream `aufkrawall/taskman` deliberately follows a strict **observation-only**
rule: it shows telemetry only when the source is guaranteed to belong to the
exact component, and avoids active tools that write to disk, put load on
hardware, or modify system state.

This fork takes a different approach: **a practical, driverless Windows
power-user toolkit inside one app**, while keeping the safety guarantees that
matter most:

- **Zero kernel drivers** — no WinRing0, PawnIO, or HWiNFO drivers (safe around
  anti-cheat systems and Windows Defender).
- **Admin-free wherever Windows allows** — NVMe temperatures, identity,
  S.M.A.R.T. health, ACPI thermal zones, benchmarks, and capacity tests all run
  without elevation on supported hardware.
- **Honest fallbacks** — unavailable sensors hide cleanly or show `—` instead
  of fabricated zeros.

## Features added in `fork-main`

### 1. Driverless Disk Temperature, NVMe Identity & S.M.A.R.T. Table
- Module: `crates/tm-platform/src/win/storage_temp.rs`
- Opens `\\.\PhysicalDrive<n>` with `dwDesiredAccess = 0` first (metadata-only,
  no admin needed on Windows 10/11 `stornvme.sys`), falling back to
  `GENERIC_READ` only on `ERROR_ACCESS_DENIED`.
- Reads the full **NVMe SMART/Health Information log (`0x02`)** and **NVMe
  Identify Controller** (plus `StorageDeviceTemperatureProperty` fallback for
  SATA/AHCI/SCSI drives).
- Tracks a `DriveFingerprint` to detect hot-swapped drives on the same disk
  number; `Unsupported` expires after 60 s instead of sticking permanently.
- Demand-gated via `TelemetryDemand::DISK_HEALTH` (queries only while
  **Performance** is open).
- Displays disk temperature on the sidebar card and 2×2 detail stat block,
  preserves drive `model` even when temperature/health are absent, keeps
  essential summary rows (**Health status**, **Power-on hours**, **Total host
  writes**) above the fold, and provides a keyboard-accessible expandable
  section with drive details (**Firmware**, **Serial number**, **Interface**,
  **Standard**, counters) and all 15 NVMe attributes (`01`–`0F`).

![Disk temperatures on Performance sidebar](docs/screenshots/fork-disk-temps.png)

### 2. CPU Temperature via ACPI Thermal Zone (PDH)
- Module: `crates/tm-platform/src/win/thermal.rs`
- Uses `PdhAddEnglishCounterW(r"\Thermal Zone Information(*)\Temperature")` so
  it works identically on localized Windows installs (no WMI/COM overhead, no
  admin rights, no kernel drivers).
- Converts Kelvin / deci-Kelvin to °C, filters out invalid readings
  (`1..=125 °C`), picks the warmest valid zone, and backs off for 60 s when the
  firmware does not expose thermal zones.
- Displays the temperature on the **CPU** sidebar card and detail view.

![CPU ACPI thermal zone temperature](docs/screenshots/fork-cpu-temp.png)

### 3. Disk Speed Benchmark (CrystalDiskMark-style)
- Modules: `crates/tm-platform/src/bench.rs`, `crates/tm-platform/src/win/disk_bench.rs`
- Collapsible **`Disk speed benchmark`** panel on **Performance → Disk**.
- Runs **`SEQ1M Q8T1`**, **`SEQ1M Q1T1`**, **`RND4K Q32T1`**, and
  **`RND4K Q1T1`** against a temporary file opened with
  `FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_OVERLAPPED` and
  4096-byte aligned pseudo-random buffers.
- Includes configurable **Passes** (`1/2/3/5`), **Size** (`64 MiB–1 GiB`),
  **Unit** (`MB/s` or `IOPS`), a cancellable `5 s` cooldown interval between
  Read/Write and profiles, and automatic temp-file cleanup (`TempFileGuard`).
- Also keeps the **`Average response time`** row always rendered (`0.0 ms`
  when idle, `—` when unmeasured) so the Disk page layout never jumps.

![Disk speed benchmark results](docs/screenshots/fork-disk-benchmark.png)

### 4. Disk / USB Capacity & Integrity Test (H2testw-style)
- Module: `crates/tm-platform/src/verify.rs`
- Collapsible **`Disk capacity test`** panel on **Performance → Disk**.
- Writes deterministic, offset-tagged 512-byte sectors (`splitmix64` seeded by
  sector index) into 1 GiB chunk files (`1.h2v`, `2.h2v`, …) inside
  `<target>\taskman_verify\`, using `FILE_FLAG_WRITE_THROUGH` on write and
  `FILE_FLAG_NO_BUFFERING` on read.
- Detects corrupted, missing, and address-wrapped sectors (counterfeit USB
  flash drives).
- Supports **`All available space`** / **`Only [N] MiB`**, **`Endless verify`**,
  **`Write + Verify`**, **`Verify`**, **`Cancel`**, and **`Delete test files`**.

![Disk capacity test completed](docs/screenshots/fork-disk-verify.png)

## Already merged upstream (from earlier PRs)

- **PR #1** — Kernel Drivers tab (SCM + catalog signatures + resizable columns)
- **PR #2** — Integrated Windows 11 title bar with centered search pill
- **PR #3** — Widget ID clash fixes (header command buttons & App history)
- **PR #4** — Services `Startup type` (delayed/trigger) and `Account` columns
- **PR #5** — `Replace Windows Task Manager` toggle moved under `Start at system login`

## Planned for `fork-main`

- **Tools** tab (Windows quick fixes: restart `explorer.exe`, `spooler`, `WSearch`, `FontCache`, `IconCache` light/hard reset, `audiosrv`/`AudioEndpointBuilder`)
- **Free RAM** (`EmptyWorkingSet`, per-process and global)
- Global **Connections** tab (TCPView-style)
- Global **Handle Finder** (locked files / handles)
- **Modules** (`Description`, `Company`) & **Threads** (`Stack` / extra columns)
- Historical resource timeline & per-process rules
