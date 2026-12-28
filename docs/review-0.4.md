# Technical Review — Sundown 0.4.0

Date: 2026-12-28
Scope: Read-only audit of `d:\hobby\sundown` at commit `9dfd4d4` (v0.4.0). No source files were modified during the review.

This describes 0.4.0. The GPUI settings window it reviews was replaced by a native one in 0.5.0. See [settings-window.md](settings-window.md).

This document preserves every finding, empirical measurement, verification note, optimization, and architectural recommendation from the 2026-12-28 multi-agent review so future agents and contributors start with complete context.

---

## 1. How This Review Was Conducted

Seven specialized agents ran against the repository in parallel, with Cargo execution serialized to respect the owner's 16 GB RAM build constraint:

| Agent | Scope |
| --- | --- |
| `graphics-media` | `app/src/frame_server.rs`, `app/src/player.rs`, `app/src/still.rs`, plus `docs/stack-decision.md`, `docs/prototype-results.md`, `docs/power-pacing-results.md` |
| `win32-desktop` | `app/src/desktop.rs`, `app/src/tray.rs`, `app/src/dialog.rs`, `app/src/main.rs` |
| `core-state` | `app/src/app.rs`, `app/src/config.rs`, `app/src/playlist.rs`, `app/src/protocol.rs`, `app/src/log.rs` |
| `settings-ui` | `settings/src/{main,view,link,thumbnail,icons}.rs`, `settings/Cargo.toml`, `settings/rust-toolchain.toml`, `settings/notices.py` |
| `repo-devops` | `install.ps1`, `README.md`, `app/README.md`, `docs/*`, `app/Cargo.toml`, `settings/Cargo.toml`, `build.rs`, `app/assets/*`, `.gitignore`, `trial/*` |
| `verifier` | Phase 1: empirical Cargo/disk/lockfile baseline. Phase 2: source-level fact-checking of every claimed bug, line reference, contradiction, and drastic proposal |
| `monitor` | Stall monitoring |

---

## 2. Empirical Baseline (v0.4.0)

### 2.1 Binaries & Installed Copies

| Artifact | Release Size | Debug Size | Notes |
| --- | ---: | ---: | --- |
| `sundown.exe` | 494,592 B (0.47 MiB / 0.49 MB) | — | Matches installed copy in `%LOCALAPPDATA%\Programs\Sundown`. `sundown.pdb` = 1.48 MB. |
| `sundown-settings.exe` | 12,316,672 B (11.75 MiB / 12.32 MB) | 58.42 MB | **24.9× larger** than `sundown.exe`. Release PDB = 2.78 MB; Debug PDB = 243.50 MB. |
| `wallpaper-prototype.exe` | 0.27 MB | — | Prototype artifact (`wallpaper_prototype.pdb` = 1.03 MB). |

Runtime snapshot during audit: `sundown.exe` PID `23872` used **82.8 MB** working set while running. No `cargo` or `rustc` processes were active.

### 2.2 `target/` Disk Footprint & Stale Artifacts

Total `target/` across the repo: **10,245.65 MB (~10.0 GB)**:

- `settings/target`: **7,413.67 MB** (`debug`: 5,351.8 MB, `release`: 2,061.9 MB)
- `app/target`: **2,332.26 MB** (`debug`: 1,447.4 MB, `release`: 884.9 MB, `flycheck0`: 0 MB)
- `prototype/target`: **499.72 MB** (`debug`: 184.7 MB, `release`: 315.1 MB)

Stale build outputs left behind from earlier renames:
- `app/target/release`: `live-wallpaper.exe` (0.30 MB), `lull.exe` (0.48 MB)
- `settings/target/debug` and `release`: `lull-settings.exe` (58.44 MB / 11.76 MB), `lull_settings.pdb` (243.49 MB / 2.78 MB)
- Stale dependency paths: `sundown-settings.d` and `app/target/release/sundown.d` still reference the deleted old directory `D:\hobby\random\projects\windows-live-wallpaper`.

### 2.3 Git & Tracked Files

- `git count-objects -vH`: 304 loose objects, **2.41 MiB**, 0 packs.
- Tracked working-tree total: **1.77 MB** (`docs/images/`: 876.9 KB; `trial/`: 54 files / 99.4 KB).
- Largest tracked files:
  1. `docs/images/settings-light.png` — 287,631 B
  2. `docs/images/settings-dark.png` — 279,986 B
  3. `THIRD-PARTY-NOTICES.md` — 260,487 B (5,485 lines, 292 table rows, 143 license blocks)
  4. `docs/images/hero.jpg` — 227,251 B
  5. `settings/Cargo.lock` — 221,931 B (216.7 KB)
  6. `docs/images/banner.jpg` — 103,102 B

### 2.4 Toolchains, Dependencies & Cargo Checks

Installed toolchains:
- `stable-x86_64-pc-windows-msvc` (`rustc 1.98.1`) — used by `app/` (which uses Rust 1.88 `let`-chains)
- `1.100.1-x86_64-pc-windows-msvc` (`rustc 1.100.1`) — pinned by `settings/rust-toolchain.toml`

Lockfile counts:
- `app/Cargo.lock`: **41** packages (9.3 KB) — single `windows 0.62.2`, `windows-core 0.62.2`, `embed-resource 3.0.12`.
- `settings/Cargo.lock`: **838** packages (216.7 KB) — **20.4× more** than `app/`.
- `prototype/Cargo.lock`: **16** packages (3.8 KB).

Duplicate crate majors in `settings/Cargo.lock` / `THIRD-PARTY-NOTICES.md`:
- `windows` ×3 (`0.57.0` via `windows-capture`/`zed-scap`, `0.61.3`, `0.62.2`)
- `windows-core` ×3 (`0.57.0`, `0.61.2`, `0.62.2`)
- `windows-result` ×4, `windows-strings` ×3, `windows-sys` ×4 (`0.61`/`0.101`, etc.), `windows-link` (`0.2`/`0.101`)
- `harfrust` (`0.5.2`, `0.12.0`), `jiff` (`0.2.46`, `1.1.1`), `hashbrown` (`0.16`/`0.17`), `getrandom` (`0.3`/`0.4`), `spin` (`0.9`/`0.10`), `miniz_oxide` (`0.8`/`0.9`), `bitflags` (`1.3`/`2.13`)

Unneeded subsystems linked or pulled into `settings/` (for a screen with ~9 controls, 9 icons, 0 text inputs, 0 network calls, 0 Markdown/HTML, 0 i18n):
- GPU/shader/graphics: `gpui 0.3.0`, `wgpu 31.0.1`, `naga 31.0.1`, `ash 0.38.0+1.3.281`
- Image decoders: `exr 1.74.3`, `tiff`, `gif`, `image-webp`, `zune-jpeg`, `qoi`, `fax`, `moxcms 0.8.2`
- SVG engine: `resvg 0.49.0`, `usvg 0.49.0`, `tiny-skia`, `svgtypes`
- HTML/Markdown parsers: `html5ever`, `xml5ever`, `markup5ever_rcdom`, `markdown`
- Editor/schema/diff crates: `lsp-types`, `schemars`, `ropey`, `similar`, `serde_json`
- HTTP/network/async: `tokio 1.55.0`, `hyper 1.13.1`, `reqwest 0.12.28`, `gpui_http_client`, `http`, `url`, `idna`, `smol`, `async-net`, `async-process`, `polling`, `notify`
- Text/i18n/misc: 11 `icu_*` crates, `harfrust`, `skrifa`, `ttf-parser`, `fontdb`, `rust-i18n`, `regex`, `rayon`, `proptest 1.12.0` (`libproptest-*.rlib` = 15.00 MB in `debug/deps`)

Icons actually used in `settings/src/icons.rs`: **9 total** (`Close`, `Folder`, `FolderOpen`, `Pause`, `Play`, `Plus` from `IconName`; `Film`, `Image`, `SkipForward` from `ExtraIcon`).

Sequential Cargo check results (`--locked -j 4`, `BelowNormal` priority):
- `app/`:
  - `cargo fmt --check`: **PASS** (exit 0)
  - `cargo test --locked -j 4`: **PASS** (21 passed, 0 failed, 0 ignored; 6.12 s build + 0.01 s run)
  - `cargo clippy --locked -j 4 -- -D warnings`: **PASS** (exit 0, 12.78 s, 0 warnings)
- `settings/`:
  - `cargo fmt --check`: **PASS** (exit 0)
  - `cargo clippy --locked -j 4 -- -D warnings`: **SKIPPED** — although `settings/target/debug` holds 5.35 GB (974 files in `deps`, 286 rlib / 286 rmeta / 23 dll), `.fingerprint` dirs for `gpui-kit`, `gpui-component`, `gpui-base`, `gpui_renderer_d3d11`, `gpui_platform*`, `gpui-07d0d0dc22925915`, and `lull-settings` are empty (0 files), no `sundown-settings` fingerprint/rlib exists, and `sundown-settings.d` points to the removed old path. Running clippy risks a multi-minute cold GPUI rebuild.

### 2.5 Source Size & Test Coverage

- `app/src/app.rs` is **939 LOC**; `settings/src/view.rs` is **778 LOC**.
- `app/` has 21 unit tests total, but **only 6** touch the core state files:
  - `app.rs`: 1 (only `exe_name()`)
  - `config.rs`: 2
  - `playlist.rs`: 2
  - `protocol.rs`: 1
  - `log.rs`: 0
  - Zero tests cover `App::handle()` / `apply()`, pause flags, 20 s release, 750 ms reopen debounce, `DeviceLost` races, `unsaved_video`, BOM/encoding/injection, `import_old()`, Run key, or `videos()` error/sort behavior.
- `settings/` has **0 unit tests**.

---

## 3. Verifier Audit: New Discovery, Nuances & Reconciled Contradictions

### 3.1 Extra Bug Found During Verification

- **`FrameSink::attach()` never resets `self.broken = false`** (`app/src/frame_server.rs:491-495`). Combined with the dropped `DeviceLost` message (`app/src/app.rs:339,475,605`), even `set_video` + `reopen` leaves `FrameSink` stuck broken forever while status reports `Playing`.

### 3.2 Unverified Hypotheses, Overstatements & Nuances

| Item | Status | Note |
| --- | --- | --- |
| +90 MB mid-clip resume RAM root cause | Hypothesis (unverified) | Needs `VMMap` / `WPA` profiling separating private heap vs DXVA surfaces vs shared GPU memory. |
| GPUI `drop_image` VRAM leak in `settings/src/view.rs` | Unverified | GPUI crate source was not inspected; confirm whether `Arc<RenderImage>` drop frees GPU atlas textures. |
| `RPC_E_CHANGED_MODE` in `settings/src/thumbnail.rs:21-24` | Minor | `is_ok()` is `false`, so `CoUninitialize()` is properly skipped and an existing STA helps Shell thumbnails. Real fix: RAII `Drop` guard + dedicated STA worker. |
| `settings/notices.py:9` excluding `proc-macro`/build deps | Not a bug | Standard practice for shipped-binary notices. The 12 missing license texts trigger `notices.py:42` (`"no text in package:"`), meaning upstream crate tarballs likely omit license files rather than a regex miss. |
| `trial/` repository bloat | Minor hygiene | `trial/` is 54 files / 99.4 KB inside a 2.41 MiB repo — not a size problem, just stale/unreferenced runs. |
| `desktop.rs:47-63` raised-desktop requirement | Deliberate choice | Targets Win11 24H2+ raised desktop; classic sibling-`WorkerW` support is a compatibility enhancement, not a regression. |
| `NEXT_WINDOW_ID` collision (`desktop.rs:23`) & `GetWindowTextW as usize` (`main.rs:298`) | Low / polish | Win32 `GetWindowTextW` returns `>= 0` and `SundownControl` uses userdata `0`. |
| `log.rs` mutex inside WinRT callbacks | Low | Only logs on state/error transitions, not per frame. |

### 3.3 Reconciled Cross-Domain Contradictions

1. **Code sharing & IPC drift**: `config.rs`, `dialog.rs`, `playlist.rs`, and `protocol.rs` are **already shared** via `#[path = "../../app/src/..."]` (`settings/src/main.rs:6-18`), so constants do *not* drift. What *did* drift is the undocumented `0`/`1` `WM_COMMAND` reply contract (`app/src/main.rs:291` checks `== 1`, while `settings/src/link.rs:94` matches `Some(_)`).
2. **`ID_PAUSE` vs idempotent commands**: `ID_PAUSE_ON` (13) and `ID_RESUME` (14) **already exist** (`app/src/protocol.rs:31-34`); `settings/src/view.rs:290` ignores them and sends toggle `ID_PAUSE`. Only `SAVER`, `AUTOSTART`, and `APP` still need idempotent commands.
3. **GPUI alternatives (WebView2 RAM correction)**: WebView2 cuts exe size and build time (`< 1 MB` / `< 90 s`), **not RAM** — it spawns ~60–150 MB of Edge helper processes while open, comparable to GPUI's 108 MB WS. Only **native Win32 (+ Direct2D/WIC or ComCtl32 v6)** cuts build time, exe size, lockfile (`838 -> 41`), toolchain split (`1.100.1 -> 1.98.1/1.88+`), 260 KB notices + 12 missing texts, *and* RAM (~15–20 MB) at once.
4. **In-process UI vs Named Pipe + workspace**: If keeping a separate `settings` exe (Win32, WebView2, or GPUI), build a Cargo workspace + `sundown-common` + per-user ACL'd Named Pipe. If folding settings into an in-process Win32 UI thread inside `sundown.exe`, settings-to-app IPC disappears (only CLI needs IPC).
5. **`player.rs` deletion vs `IMFSourceReader`**: Complementary, not conflicting. Delete `player.rs` now (after moving `create_device()` into `frame_server.rs`); defer `IMFSourceReader` until profiling proves the +90 MB root cause and a `trial/` spike beats `MediaPlayer`.
6. **Multi-monitor**: Must be co-designed across `desktop.rs` (per-`HMONITOR` host + `rcWork` coverage), `frame_server.rs` (shared D3D device + per-monitor swap chains), and `still.rs` (`GetMonitorDevicePathAt` + per-monitor `SetWallpaper`).

### 3.4 Line-Number Corrections Applied in This Document

The following citations were corrected by `verifier` against source:
- `app/src/main.rs:815-821` (not `813-818`)
- `app/src/main.rs:291` (not `283`)
- `app/src/main.rs:754-777` (`.gif` at `757-761`, `is_dir` at `762-766`; not `764-772`)
- `settings/src/view.rs:209` (not `208`)
- `settings/Cargo.toml:20` (`Win32_Security`; not `19`)
- `app/src/protocol.rs:31,33` (not `30,32`)

---

## 4. Verified Sound / Clean Areas

Future agents do not need to re-audit or disturb these invariants:

- `ID3D11Multithread::SetMultithreadProtected(true)` IS enabled (`app/src/player.rs:223`). Ignoring its `BOOL` return is correct (it reports the previous state), and `cast()?` is checked.
- `unsafe impl Send for FrameSink` (`app/src/frame_server.rs:461`) is sound under `Mutex<FrameSink>`: `IDCompositionDevice` is free-threaded when serialized, `MediaPlayer` and `CreateDirect3D11SurfaceFromDXGISurface` are agile/FTM, and `app/src/main.rs:381` calls `RoInitialize(RO_INIT_SINGLETHREADED)`.
- No WinRT delegate/callback reference cycles in `Decoder::open` (`app/src/frame_server.rs:250-339`). `enabled.store(false, Release)` + `Remove*` + `Close()` + `sink.lock()` in `Decoder::drop` (`app/src/frame_server.rs:369-389`) forms a clean drain barrier against in-flight `VideoFrameAvailable` callbacks.
- `player.rs:142-165` local drop order unwinds `composition` -> `engine_ex` -> `engine.Shutdown()` -> `device` -> `MFShutdown()` -> `CoUninitialize()` cleanly.
- `BGRA` -> `24bppBGR` channel order matches across `app/src/frame_server.rs:598-601` and `app/src/still.rs:154`.
- `CoTaskMemFree` is called properly in `app/src/still.rs:49`.
- `copied_text` (`app/src/main.rs:727-750`) uses `read_unaligned`, bounds/alignment checks, `COPY_MAX_BYTES`, and rejects `0 | \r | \n`.
- `power_setting` (`app/src/main.rs:780-794`) uses `offset_of!`, `read_unaligned`, and `length >= 4`.
- `GetMessageW` loop (`app/src/main.rs:429`) handles `-1`.
- `WM_POWERBROADCAST` returns `LRESULT(1)` (`app/src/main.rs:875`).
- `WM_APP_TRAY` anchor decoding (`app/src/main.rs:717-718`) sign-extends negative multi-monitor coords properly.
- `cover_proc` `lparam` lifetime is synchronous and stack-scoped.
- `Tray::draw_icon` deletes `color` and `mask` bitmaps immediately after `CreateIconIndirect`.
- `Desktop::attach` drops `hwnd` via `Desktop::drop` if `SetWindowPos` or `is_alive()` fails.
- `dialog.rs:38` filter extensions match `playlist.rs:5` (though duplicated — see below).
- `settings/src/thumbnail.rs:30-36` wraps `HBITMAP` in `Drop` calling `DeleteObject`, and `thumbnail.rs:71,81` pairs `GetDC(None)` / `ReleaseDC(None, screen)` with no intervening early return.
- `Win32_Security` in `settings/Cargo.toml:20` IS used (`CreateMutexW`).
- `apply_theme` (`settings/src/main.rs:98-115`) passes contrast (~6.8:1 dark, ~6.2:1 light), though it overrides High Contrast.
- `app/assets/make_icon.py` is byte-reproducible on Python 3.13.14 + Pillow 12.3.0 (`sundown.png` 10,319 B, `sundown.ico` 26,890 B).

---

## 5. Complete Findings by Subsystem

### 5.1 Graphics, Media & Still Wallpaper

**High**
1. **`DeviceLost` silently dropped + `broken` never reset** — `app/src/app.rs:339,474-475,605,847`, `app/src/frame_server.rs:491-495,498,621-624`.
   `DeviceLost` belongs to `FrameSink` (the D3D device), not the decoder. When `FrameSink::present` hits `DXGI_ERROR_DEVICE_REMOVED`/`_RESET`/`_HUNG`, it sets `self.broken = true` and posts `WM_APP_DEVICE_LOST(gen)`. If `Event::Release` (`app.rs:339`) or `set_video` (`app.rs:605`) bumps `self.generation` first, `app.rs:475` drops the message. Worse, `FrameSink::attach()` (`frame_server.rs:491-495`) never resets `self.broken = false`. Result: `FrameSink` ignores every frame forever, never reposts, and status claims `Playing`.
   *Fix*: separate `device_epoch` from `decoder_generation`; reset `self.broken = false` inside `attach()`.
2. **Same-millisecond / clock-skew `still-*.png` self-deletion** — `app/src/still.rs:103-119`.
   `stamp` uses `SystemTime::now()...as_millis()`. Two `set()` calls in the same ms (or backward clock jump) generate `path == before`, overwrite the active wallpaper in place, and then `if is_still(&before) { remove_file(before); }` deletes the active wallpaper.
   *Fix*: guard `before != path` and append a monotonic counter / nanos or retry while `path.exists()`.
3. **Non-DXGI setup errors falsely burn the 60 s device-lost budget; `Ok((0, 0))` locks swap chain** — `app/src/frame_server.rs:502-517,711-714`, `app/src/app.rs:474-487`.
   Any error from `natural_size(media)` or `create_video(natural)` calls `self.lose_device()`, sets `broken = true`, posts `WM_APP_DEVICE_LOST`, and consumes `device_reopened`. Also `natural_size()` can return `Ok((0, 0))` before video metadata settles; `needs_rebuild` (`frame_server.rs:438`) accepts it, `cover_fit` falls back to `(display, scale = 1.0)` (`frame_server.rs:403-412`), `check_size` turns `false`, and the swap chain stays locked at `(0, 0)`.
   *Fix*: wait/skip when `w == 0 || h == 0`; only call `lose_device()` on actual DXGI removal codes or `GetDeviceRemovedReason().is_err()`.
4. **Device-lost recovery misses `Commit()` / `capture()`, has zero backoff, and never clears `device_reopened`** — `app/src/frame_server.rs:529-536,560-605`, `app/src/app.rs:43,474-488`.
   - `self.device.Commit()` (`frame_server.rs:529`) only logs once via `reported_error`; it ignores `DXGI_ERROR_DEVICE_REMOVED`/`_RESET`/`_HUNG` and `GetDeviceRemovedReason()`.
   - `capture()` (`frame_server.rs:560`) ignores `self.broken` and returns errors without calling `lose_device()`.
   - `app.rs:486-487` calls `detach()` and `apply()` -> `open()` synchronously with zero backoff; during a 1–5 s GPU driver update/TDR reset, immediate `D3D11CreateDevice` can fail immediately and escalate to permanent `fail()` (or skip the whole playlist). A second unrelated GPU reset (dock/MUX switch) within 60 s fails permanently because `device_reopened` is never cleared after healthy playback.
5. **`still.rs` multi-monitor & partial-failure corruption** — `app/src/still.rs:44,109-118,126-143`, `app/src/app.rs:664-690`.
   - `GetWallpaper(PCWSTR::null())` returns `""` (`S_FALSE`) when monitors have different wallpapers, giving a misleading "not a single picture" error. When monitors share a wallpaper, `SetWallpaper(PCWSTR::null(), ...)` overwrites *all* monitors, not just the primary display.
   - In `restore()`, if monitor 2 changed while monitor 1 kept `still-*.png`, `is_still(&still)` is false, `restore()` returns `Ok(false)`, and `app.rs:689` drops `original_wallpaper`, losing the backup and leaking the PNG.
   - If `SetWallpaper` succeeds (`still.rs:109`) and `SetPosition(DWPOS_FILL)` fails (`still.rs:110`), `set()` returns `Err`, so `app.rs:666` never saves `original_wallpaper`, stranding the still with no Restore option.
6. **Orphaned `still-*.png` cleanup gaps** — `app/src/still.rs:55-61,103-143`.
   Old `still-*.png` files are never swept on manual wallpaper change before Restore (`still.rs:129`), crash between `save()` (`still.rs:108`) and `SetWallpaper`, or Lull->Sundown migration (`old_dir()`). `is_still()` compares Windows paths case-sensitively and matches any `still-*.png` rather than digits.

**Medium**
7. **`capture()` `unsafe` preconditions missing & stale-frame capture race** — `app/src/frame_server.rs:135-139,560-605`, `app/src/app.rs:295-300`.
   - `mapped.pData` is never checked for null and `mapped.RowPitch` is never checked `>= width * 4` before `slice::from_raw_parts` (`frame_server.rs:594-597`). (`panic = "abort"` makes missing `Unmap` on OOM moot in release, though not in tests.)
   - `can_capture()` (`app.rs:295`) only checks `!player.is_released()`. During `replace()` -> `reopen()` (before the new clip's first frame) or while `held == true` during a resume seek, `sink.video` still shows the *previous* clip's `shown = true` and `natural` size; `capture()` allocates at the old size and calls `CopyFrameToVideoSurface` on the new decoder (capturing frame 0, blank, or error).
8. **`cover_fit()` zero-display guard, half-pixel blur at `scale == 1.0`, and missing `SetClip`** — `app/src/frame_server.rs:403-432,672-680`.
   - `display.0 == 0 || display.1 == 0` is unguarded (yields `buffer: (1, 1), scale: 0.0`).
   - Odd overflow widths (e.g., `3840x2160` on `1920x1200` -> `bw = 2133, scale = 1.0, offset = (-106.5, 0.0)`) apply a 0.5 px offset with `DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR`, blurring every pixel of a 1:1 frame. Round `offset` to integer pixels when `scale == 1.0`.
   - `create_video()` sets no `visual.SetClip` (safe for 1 monitor today via child HWND clipping; breaks if sharing an HWND across monitors).
9. **`is_managed_by_windows()` misses slideshows & virtual-desktop wallpapers** — `app/src/still.rs:66-78,91`.
   Only checks `BackgroundType != 0`. Ignores `IDesktopWallpaper::GetStatus()` (slideshow state), ignores Win11 per-virtual-desktop wallpapers (`Explorer\VirtualDesktops\Desktops\{GUID}\Wallpaper`), and will back up volatile cached files (`TranscodedWallpaper` / Spotlight cache) if `BackgroundType` is absent.
10. **Pause/resume races in `Decoder` seek-hold logic** — `app/src/frame_server.rs:183,297-339,358-364`.
    - `MAX_HOLD` starts on the first held frame and never checks `enabled` or resets on pause. Pausing before `SeekCompleted` and resuming >2 s later immediately drops `held` on the next frame, flashing frame 0.
    - If `start.is_some()` and the user pauses then resumes before `MediaOpened`, `set_paused(false)` calls `media.Play()` (`frame_server.rs:363`) before `MediaOpened` calls `SetPosition(start)` (`frame_server.rs:298`).
11. **`file_uri()` `UrlCreateFromPathW` limit** — `app/src/frame_server.rs:716-733`.
    Shlwapi rejects paths beyond `INTERNET_MAX_URL_LENGTH` (~2083 chars) and mishandles `\\?\` verbatim paths.

**Low**
12. **`player.rs` legacy defects & UI-thread stalls** — `app/src/player.rs:85-99,242-243,273`.
    No cover-fit (`UpdateVideoStream`), no device-lost recovery, no capture, no kept-frame release, no resume position, deprecated `MF_MEDIA_ENGINE_BROWSER_COMPATIBILITY_MODE_IE_EDGE`, and synchronous `result.recv()` / `worker.join()` on the UI thread. Also `app/src/still.rs:176` test panics if `APPDATA` is unset.

**Note on the +90 MB mid-clip resume RAM penalty** (`app/src/frame_server.rs:178-188,297-308`, `app/README.md:188`):
- Not a Rust leak: Sundown allocates ~64 B extra on `start.is_some()`, memory never grows across cycles, and `Decoder::drop()` frees it completely.
- *Hypothesis (needs `VMMap` / `WPA` confirmation)*: triggering any non-zero start (`SetPosition` before/after open, `RealTimePlayback = false`, or `CreateWithStartTime`) moves `MediaPlayer`/`MFMediaEngine` out of the linear GOP-0 path into a seek/scrub topology that retains a one-time ~90 MB pool (~11 BGRA or ~29 NV12 1080p frames + DPB/staging) until `MediaPlayer::Close()`.
- Tactical experiments before any rewrite:
  1. Profile `Private Bytes` vs `Shared GPU Memory` at start=0 vs start=5.77 s.
  2. Test calling `sink.trim()` right after `SeekCompleted` (today `trim()` only runs in `Decoder::drop`).
  3. Test keyframe-aligned seeks.
  4. Optionally widen `MIN_SEEK` / restart at 0 for very short loops if RAM beats seamless resume.

**Note on `CopyFrameToVideoSurface` overhead** (`app/src/frame_server.rs:526,644`):
Ultrawide/aspect-mismatched clips allocate an uncropped BGRA swap chain (e.g., `2592x1080` for 4K ultrawide on 1080p) and convert pixels DComp later crops away. BGRA is 4 B/px vs 1.5 B/px NV12. This likely contributes to the 14.0–14.9% Video Decode counter vs 6.2% in FeatherWall (`docs/stack-decision.md:25-30`, though `docs/power-pacing-results.md:17-18` showed equal 0.10 W vs 0.11 W PP1 power and 14.2% CPU). Also verify `f64 -> f32` rounding and test non-square PAR / rotated phone MP4s (unverified today).

---

### 5.2 Win32 Desktop Host, Coverage, CLI & Tray

**High**
1. **Unconditional stop on any top-level `WorkerW` breaks coverage detection** — `app/src/desktop.rs:275,290-292`.
   `cover_proc` terminates `EnumWindows` on `hwnd == search.shell || is_desktop_class(hwnd)` without checking `IsWindowVisible` or wallpaper ownership. Any unrelated/hidden top-level `WorkerW` above normal apps stops the walk early, so Sundown thinks the desktop is uncovered and never pauses. Worse on Win11 24H2+ raised desktop, where the real wallpaper `WorkerW` is a child of `Progman`, so any top-level `WorkerW` is guaranteed non-desktop.
2. **`shutdown()` silently skips cleanup when `APP` is mutably borrowed** — `app/src/main.rs:489-493,881-890`.
   If `WM_ENDSESSION` or `WM_DESTROY` arrives inside a nested COM/WinRT pump or `SendMessageTimeoutW` while `app.handle(...)` holds `APP`, `try_borrow_mut()` fails and `shutdown()` returns without dropping `App` (leaving power/session hooks registered, no `"Stopped"` log, and a ghost tray icon if Windows terminates after `WM_ENDSESSION`).
3. **Missing null check on `CreateDIBSection` bits pointer (UB risk)** — `app/src/tray.rs:159-160`.
   `copy_nonoverlapping` writes to `bits` without checking `!bits.is_null()` after `CreateDIBSection` returns `Ok`.
4. **Uninitialized 1bpp icon mask bitmap + unchecked handle** — `app/src/tray.rs:161-162`.
   `CreateBitmap(n, n, 1, 1, None)` allocates an *uninitialized* mask (Win32 contract) and does not check handle validity before `CreateIconIndirect`.

**Medium**
5. **`WM_COPYDATA` bypasses `MODAL` guard, corrupting open tray menu indices** — `app/src/main.rs:834-837` (contrast `WM_COMMAND` at `815-821`).
   `COPY_TOGGLE_APP` / `COPY_VIDEO` / `COPY_PLAYLIST` mutate `app.pause_apps()` / `app.config` while the menu is open; clicking `ID_APPS + i` (`main.rs:690-694`) then toggles the wrong app.
6. **Cross-file bug: `settings` ignores busy `LRESULT(0)` from `WM_COMMAND`** — `app/src/main.rs:815-821`, `settings/src/link.rs:93-95`.
   `main.rs` returns `0` when `MODAL` is true (CLI checks `== 1` at `main.rs:291`), but `link.rs:94` matches `Some(_) => Ok(())`, silently reporting success when commands are dropped.
7. **`ask()` discards `SendMessageTimeoutW` return value** — `app/src/main.rs:239-253,293`.
   Timeouts (hung/slow open/network playlist scan) and `ERROR_ACCESS_DENIED` (UIPI against an elevated instance) both leave `reply = 0`, misreporting `"the running instance is busy; close its menu and try again"`.
8. **`HMENU` leak on partial failure in `build_menu`** — `app/src/main.rs:536-559,571,583,599`.
   `Menu(HMENU)` has no `Drop`; if the 2nd or 3rd `Menu::new()?` fails, earlier menus leak.
9. **`HICON` leak on partial failure in `Tray::new`** — `app/src/tray.rs:39-41`.
   If the 2nd or 3rd `draw_icon()?` fails, earlier icons are never destroyed.
10. **`IFileOpenDialog::Show` swallows all COM errors as cancel** — `app/src/dialog.rs:81-83`.
    Checks `.is_err()` instead of `HRESULT::from_win32(ERROR_CANCELLED.0)`. Also `owner` is hidden 0×0 `SundownControl` at `(0,0)` (`main.rs:399-410`), and `NIN_SELECT` (`main.rs:709-711`) never calls `SetForegroundWindow`, risking mispositioned or background dialogs.
11. **`GetWindowRgnBox` rejects `SIMPLEREGION` (rectangular) windows** — `app/src/desktop.rs:333`.
    Checks `.0 != 0` instead of distinguishing `SIMPLEREGION` (2) from `NULLREGION` (1) / `COMPLEXREGION` (3).
12. **Translucent DirectComposition / Mica / Acrylic windows treated as opaque** — `app/src/desktop.rs:313-321`.
    Only checks `WS_EX_LAYERED`, ignoring `WS_EX_NOREDIRECTIONBITMAP` / `DWMWA_SYSTEMBACKDROP_TYPE` (transparent Windows Terminal, WinUI 3, VS Code vibrancy, GPUI overlays), causing premature pauses.
13. **Interactive CLI prints nothing (no `AttachConsole`)** — `app/src/main.rs:1`.
    `app/README.md:35,39` documents `| Out-Host`, so bare `sundown --help` / `--status` / errors in PowerShell, `cmd.exe`, or bash emit zero output.
14. **UIPI & elevated-instance handling absent** — `app/src/main.rs:211-215,239-253,331-335`.
    Unelevated callers fail `CreateMutexW` with raw `ERROR_ACCESS_DENIED` instead of reporting an elevated instance, and `WM_COMMAND`/`WM_COPYDATA`/`WM_CLOSE` fail silently under UIPI.
15. **Silent `panic = "abort"` crashes with zero log trace** — `app/Cargo.toml:51`, `app/src/main.rs:1`.
    No `std::panic::set_hook` writes to `wallpaper.log`, so panics vanish without diagnostics or tray cleanup.
16. **Re-entrancy inside `TrackPopupMenuEx` / `IFileOpenDialog::Show`** — `app/src/main.rs:459-476,639-659,700-723`.
    `MODAL` does not block `WM_TIMER` (`TIMER_POLL`, `TIMER_RELEASE`), `WM_APP_MEDIA_FAILED`, or `WM_APP_DEVICE_LOST`, so `open()`, `Desktop::attach()`, and `tray.balloon()` run re-entrantly inside shell modal pumps on the STA thread.
17. **Hard-coded raised-desktop assumption (Win11 24H2+ only)** — `app/src/desktop.rs:47-63`.
    Deliberate target choice, not a regression, *but* ignores `0x052C` `SendMessageTimeoutW` result, sends `(0,0)` unconditionally after `(0xD,1)`, and rejects classic sibling top-level `WorkerW` sessions (Win10, Win11 22H2–23H2, ExplorerPatcher, StartAllBack, fallback Explorer).
18. **`is_alive()` blind spots + `wallpaper_worker` first-match only** — `app/src/desktop.rs:140-158,179-181`.
    If `self.worker` was `None` at attach time (`:66`), later `WorkerW` creation below `self.hwnd` is ignored (`GW_HWNDNEXT` only catches insertion directly below `icons`). Does not re-check parent/icon styles or visibility, and `FindWindowExW` inspects only the first child `WorkerW`.
19. **`--stop` waits 10 s and exits 1 when deferred by modal loop** — `app/src/main.rs:329-344,839-845`.
    Reports failure even though `CLOSE_DEFERRED` exits once the menu/dialog closes. Also `GetWindowThreadProcessId` return / `pid == 0` is unchecked (`:331`).
20. **CLI flag & forwarding bugs** — `app/src/main.rs:132-174,365-368`:
    - `sundown --media-engine` / `--frame-server` while already running silently ignores the flag, opens Settings, and exits `0` (`:365`).
    - `Command::Help` arm at `:365` is dead code (already returned at `:201`).
    - `--folder --pause` consumes `--pause` as the path (`:144`).
    - Single-dash flags like `-v` parse as video paths (`:161-165`).
    - `--help --bogus` succeeds while `--bogus --help` errors (`:160-161`).
    - `--media-engine --frame-server` silently lets the last win.

**Low**
21. **Weak `owns_window()` sentinel** (`desktop.rs:23,108-109,161-166`) — `NEXT_WINDOW_ID` starts at `1` (practically low risk; `SundownControl` uses userdata `0`).
22. **`status_text` casts `GetWindowTextW` `i32` directly `as usize`** (`main.rs:298`) — polish (Win32 returns `>= 0`).
23. **UTF-16 surrogate-pair splitting on tray text truncation** (`tray.rs:108-116`) — slicing non-BMP filenames at `field.len() - 2` can leave an unpaired high surrogate before `\0`.
24. **`Tray::add()` confuses `NIM_SETVERSION` failure with `NIM_ADD` failure** (`tray.rs:67-72`) — leaves a legacy v0 icon sending `WM_LBUTTONUP`/`WM_RBUTTONUP` while logging `"not added yet"`. `update()`/`balloon()` (`:75-91`) ignore `Shell_NotifyIconW` returns.
25. **Static launch-time tray icon DPI** (`tray.rs:35-41`) — `GetDpiForSystem()` is cached; icons never rebuild on `WM_DPICHANGED`.
26. **Missing keyboard activation on tray icon** (`main.rs:700-701`) — ignores `NIN_KEYSELECT` (`Win+B` + Enter/Space).
27. **`Uncovered::hide` lacks merge/cap** (`desktop.rs:227-263`) — disjoint 4-strip subtraction is exact and overflow-safe for real monitor coords, but alternating thin crossing overlays can multiply `parts.len()` by `~3^k`.
28. **`FindWindowW` class-name spoofing** (`main.rs:318`) — any same-session process can register `"SundownControl"` and hijack IPC.
29. **All `WM_COMMAND` IDs exposed externally** (`main.rs:815-821`) — any same-user process can trigger `ID_CHOOSE` / `ID_PLAYLIST` (modal hang) or `ID_EXIT`. Also `build_menu` silently caps `pause_apps` at `MAX_APPS = 50` (`:585`) while `run_command` (`:690-694`) does not.
30. **Minor Win32 hygiene**: `SetProcessDpiAwarenessContext` result ignored and no `RT_MANIFEST` (`main.rs:373`); `CreateMutexW` + `GetLastError` coupling (`main.rs:211-212`); `ask_with_path` skips pre-checking `COPY_MAX_BYTES` (`main.rs:255-261`); `dialog.rs:62` `choose_program` omits `ProgramFiles(x86)` / `%LOCALAPPDATA%\Programs`; `dialog.rs:85` lacks defensive `name.is_null()`, RAII `CoTaskMemFree` guard, and STA doc comment; `show_menu` ignores `SM_MENUDROPALIGNMENT` (`main.rs:646`); `width`/`height` cast to `u32` without `> 0` check (`desktop.rs:72-73`); `desktop.rs:396` fails on PPL/anti-cheat games (clears `reason::APP`); `main.rs:274,281` scans folder synchronously twice (CLI + UI); `Control::Next` reads `config.ini` instead of live state.

---

### 5.3 Core State Machine, IPC, Config, Playlist & Logging

**Critical / High**
1. **`DeviceLost` dropped after `Release` / `set_video`** — see Section 5.1 #1.
2. **Pending-video save loss + partial config commit + `Config::load()` wipe hazard** — `app/src/app.rs:388-395,415-421,547,739,753-757,811-825`, `app/src/config.rs:82-87`.
   - Choosing a video while covered/paused/locked leaves `unsaved_video = true`; exiting before open loses it.
   - `Event::Video` immediately saves `paused=false` (`app.rs:391,395`) and possibly `playlist=` (`app.rs:388`) while keeping the *old* `video`. Restarting before open unpauses and disables the playlist on the old video.
   - `Event::Playlist(Some)` saves the new `playlist` and `paused=false` while keeping the old `video` outside the folder (`app.rs:420-421`).
   - `save()` reads `Config::load().video` while `unsaved_video` is true (`app.rs:815`). Any transient read failure (AV lock, sharing violation, bad UTF-8/UTF-16) returns `Config::default()` (`video: None`) and **permanently wipes `video=`**.
   - `opened()` runs synchronously right after `Player::open()` / `player.resume()` returns `Ok` (`app.rs:547,739`), before `MediaOpened` or first frame. Corrupt or audio-only files pass `SetSource`+`Play` and get saved before async `MediaFailed` fires (contradicting `app/README.md:62`).
3. **Config persistence not crash-durable & swallows read errors** — `app/src/config.rs:82-87,156-162`.
   - `fs::rename` lacks `File::sync_all()` / `MOVEFILE_WRITE_THROUGH` (0-byte/null `config.ini` risk on power loss).
   - No retry on `ERROR_SHARING_VIOLATION` / `ERROR_ACCESS_DENIED`; fixed `config.ini.tmp` name (clobber/orphan risk); no cleanup on failure.
   - `Config::load()` silently maps every I/O or UTF-8 error to `Config::default()` with zero logging (causes UI flicker in `settings/src/link.rs:44` and permanent video wipe via `app.rs:815`).
4. **IPC spoofing, UIPI blindness & reply-contract drift** — `app/src/protocol.rs:12,16-36,83-115`, `app/src/main.rs:239-249,262,291,318,754-777,815-821`, `settings/src/link.rs:93-95,125,131-149`.
   - `main.rs:815-821` returns `LRESULT(0)` when `MODAL` blocks `WM_COMMAND`; `main.rs:291` checks `== 1`, while `settings/src/link.rs:94` accepts `Some(_)`.
   - `run_text_command` returns `true` for `.gif` (`main.rs:757-761`, rejected later in `app.rs:378`) and empty folders (`main.rs:762-766`, rejected later in `app.rs:406-408`). CLI exits `0`; Settings shows no error.
   - `FindWindowW` performs no PID/image/SID check.
5. **Unbounded `Desktop::attach()` retry storm** — `app/src/app.rs:707-719`, `app/src/desktop.rs:45-53`.
   When `attach()` fails, `TIMER_POLL` retries every 250 ms forever with no backoff or cap, blasting `Progman` with 2× synchronous `SendMessageTimeoutW(0x052C, ..., 1000ms)` (8 calls/s; up to 2 s UI-thread stall per tick). `attach_error_logged` hides repeats.
6. **Non-idempotent toggle commands + split-brain status/config reads** — `app/src/protocol.rs:22-25,31-34,68-78`, `settings/src/view.rs:209,274,290,534,570`, `settings/src/link.rs:44`.
   `ID_SAVER`, `ID_AUTOSTART`, `ID_PAUSE` (even though `ID_PAUSE_ON`/`ID_RESUME` already exist), and `COPY_TOGGLE_APP` toggle against a 500 ms stale poll. `Status` omits `playlist`, `playlist_minutes`, and manual `paused`, forcing `view.rs:274` to read `config.paused` from disk.

**Medium**
7. **Status encoding/decoding lacks strictness and version field** — `app/src/protocol.rs:83-115`, `app/src/app.rs:867-868`.
   - `Status::decode()` ignores extra lines after field 5 (`lines.next().is_none()` unchecked), so `\n` in a path shifts fields and future v0.5 fields silently parse as v0.4.
   - `can_capture` maps any non-`"1"` string to `false` instead of `None`.
   - `SetWindowTextW` return value is ignored while `self.published = published` runs unconditionally (`app.rs:867-868`); long `\\?\` paths exceeding `u16::MAX` bytes desync.
   - `settings/src/link.rs:130-134` has a `GetWindowTextLengthW` -> `GetWindowTextW` TOCTOU truncation race.
   - `to_string_lossy()` (`protocol.rs:84`, `config.rs:133`, `playlist.rs:22`) corrupts unpaired UTF-16 surrogates in valid Windows paths into `U+FFFD`.
8. **INI parser/serializer bugs** — `app/src/config.rs:89-154`.
   - UTF-8 BOM (`\u{FEFF}`, written by PowerShell 5.1 / Notepad) is not stripped, silently dropping key #1 if no comment precedes it. UTF-16 files fail `read_to_string` and silently wipe to defaults.
   - `value.trim()` strips significant leading/trailing spaces in paths; inline comments break booleans (`paused=true ; note` -> `false`); quotes are kept literally; `[section]` headers are ignored; unknown keys/comments are dropped on save.
   - `to_text()` does not escape `\r`/`\n` (config-line injection). `pause_apps` splits on `;` with no escaping despite NTFS allowing `;` in filenames (`foo;bar.exe`). `app.rs:435-443` `ToggleApp` omits `exe_name()` and `desktop.rs:407` allows `;`, so tray `ID_ADD_APP` writes `foo;bar.exe` which reloads as `["foo", "bar.exe"]`.
   - Invalid `playlist_minutes` silently defaults to `30`; `original_position` is never bounds-checked before `DESKTOP_WALLPAPER_POSITION(original.position)` (`still.rs:140`).
9. **Lull -> Sundown migration bugs** — `app/src/config.rs:65-79`.
   - Non-atomic `fs::copy` writes directly to `config.ini`; mid-copy failure leaves a truncated file and `!new.exists()` prevents retry.
   - Does not call `create_dir_all` (relies on `main.rs:375`, which ignores errors), does not log copy failure, does not copy Lull's `still-*.png` (so `still.rs:55-62` must reference `%APPDATA%\Lull` indefinitely — verified `%APPDATA%\Lull` still exists on this PC), and `settings` never calls `import_old()` if opened before `sundown.exe` 0.4.0.
10. **Registry Run key blind spots** — `app/src/config.rs:173-204`.
    - `autostart_enabled()` checks value existence only, not target path (stale/moved/dev builds show checked) and ignores `HKCU\...\Explorer\StartupApproved\Run` (Task Manager disables stay invisible).
    - `set_autostart()` does not strip `\\?\` prefixes, ignores `REG_EXPAND_SZ`, and is `pub` in a module shared with `sundown-settings.exe` (footgun if called from Settings).
11. **Playlist bugs & I/O hammering** — `app/src/playlist.rs:14-34`, `app/src/app.rs:388,417,640-645`, `settings/src/link.rs:61`.
    - Case-sensitive `Path` equality (`playlist.rs:31`, `app.rs:417`, `app.rs:388`): `d:\videos\a.mp4` vs `D:\Videos\a.mp4` or `/` vs `\` breaks Next, turns off the playlist, or jumps to index 0.
    - Single-video recovery deadlock: when `videos == [a.mp4]` and `self.failed == true`, re-picking the folder calls `play_next()`, `playlist::next()` returns `None` (`playlist.rs:33`), and `self.failed` stays `true` forever.
    - `playlist_failures` (`app.rs:640`) is never reset on healthy playback. `playback_failed` calls `playlist::videos()` twice (`app.rs:645` + `626`).
    - `playlist::videos()` swallows all `read_dir` errors (`playlist.rs:15-18`), treating an offline NAS/USB drive as an empty folder. `settings/src/link.rs:61` calls it every 500 ms (disk/OneDrive hydration churn).
    - Lexicographical sort (`playlist.rs:22`) puts `clip10.mp4` before `clip2.mp4` instead of natural sort (`StrCmpLogicalW`).
12. **Other `app.rs` state-machine issues**:
    - `resume()` failure (`app.rs:543-558`) falls through to `detach()` + `open()`, opening the bad file twice.
    - `uncovered_polls` is not reset when `TIMER_POLL` stops (`app.rs:522,530`), bypassing the 750 ms `REOPEN_POLLS` debounce after manual pause/unlock.
    - `video_since` tracks `Instant::elapsed()` including paused/standby time (`app.rs:321-326`), so uncovering after a long pause immediately skips the clip.
    - `Status.reason` is populated even for `State::Failed` / `State::Idle` (`app.rs:859-866`), contradicting `protocol.rs:70`.
    - `App::new` does not query session lock (`WTSQuerySessionInformationW`) or `GUID_ENERGY_SAVER_STATUS` directly (`app.rs:225-231`), relying on `pump_pending()`, and ignores `tray.add()` failure on `TaskbarCreated` (`app.rs:492`) with no retry.
    - `set_video` forces the 750 ms `REOPEN_POLLS` wait if covered when a user explicitly selects a clip, and leaves `release_armed` set.
13. **Unbounded log growth & lost crash logs** — `app/src/log.rs:13-32`.
    `File::create` truncates only at startup (destroying previous-run crash logs that `README.md:160` asks users to attach), then grows unbounded on a resident daemon logging every cover/uncover transition (`app.rs:875`).

**Low**
- `log.rs:22-25` omits date, PID/TID, level, and app version; ignores `init()`/`write()`/`Mutex` errors; writes to `stderr` unconditionally despite doc comment (`log.rs:1`); unbuffered `WriteFile` under a global `Mutex` (only fires on state/error transitions).
- `app.rs:908` logs `"Stopped; stock wallpaper restored"` even when a still remains or nothing attached.
- `app.rs:398-402` shows `"The playlist folder has no other video."` when no playlist is set.
- `app.rs:640` retries missing/broken files every cycle (no cooldown/blacklist).
- `playlist.rs:5` `EXTENSIONS` is duplicated in `dialog.rs:38`.
- `protocol.rs:16-19` keeps legacy `0x4c57_` ("LW") magic constants and sparse command IDs without range constants.
- `playlist.rs` has no shuffle mode or timer persistence across restarts.

---

### 5.4 Settings UI (`settings/`)

**High**
1. **Silent drop of `WM_COMMAND` failures** — `settings/src/link.rs:93-95`, `app/src/main.rs:291,754-777,815-821`.
   `Some(0)` (returned when `MODAL` blocks `WM_COMMAND`) is treated as `Ok(())`. Pause, Next, Playlist off, Interval, Energy Saver, Autostart, Use this frame, and Restore all silently no-op when a menu or dialog is open. Also `ID_AUTOSTART`/`ID_STILL`/`ID_RESTORE` return `1` before checking success, and `run_text_command` returns `true` for `.gif` and empty folders.
2. **Hardcoded undocumented GPUI class `"Zed::Window"`** — `settings/src/main.rs:125`.
   `show_existing()` breaks silently if GPUI/`gpui-kit` renames its class. Also `main.rs:39-43` leaks the `CreateMutexW` `HANDLE` (no RAII wrapper; harmless at exit, inconsistent with `app/src/main.rs:180-186`), and a fast double-launch before window creation silently fails to focus.
3. **`SIIGBF_BIGGERSIZEOK` unbounded thumbnail RAM/VRAM blowup** — `settings/src/thumbnail.rs:46,70`, `settings/src/view.rs:33,120-121`.
   Shell may return cached 1024px–1080p frames unscaled. `width * height * 4` has no downscale and no `checked_mul`, cached across up to 60 `RenderImage`s. *(Unverified: confirm whether `gpui 0.3` / `gpui-kit 1.1.0` frees atlas textures on `Arc<RenderImage>` drop without calling `drop_image`.)*

**Medium**
4. **`GetWindowTextLengthW` / `GetWindowTextW` TOCTOU misclassifies Sundown 0.4 as `TooOld`** — `settings/src/link.rs:45-50,130-134`, `app/src/protocol.rs:95-115`.
   Truncated lines 4 or 5 make `Status::decode` return `None` (`Link::TooOld`) or flip `can_capture` to `false`.
5. **Torn `Snapshot::read()` + silent `Config::load()` fallback flickers UI** — `settings/src/link.rs:43-68`, `settings/src/view.rs:65-72,95-113`, `app/src/config.rs:84-87,157-159`.
   Four unsynchronized reads can mix pre- and post-command state; transient read error resets toggles and clears the strip for 500 ms; missing poll sequence/generation counter lets an older poll overwrite a newer command result.
6. **Non-idempotent toggle commands + no in-flight guard** — `settings/src/view.rs:95-113,290,534,551,570,597`.
   `view.rs:290` sends `ID_PAUSE` instead of existing `ID_PAUSE_ON`/`ID_RESUME`. `ID_SAVER`, `ID_AUTOSTART`, and `COPY_TOGGLE_APP` lack disabled/in-flight state. Double-clicking `Start Sundown` spawns two processes.
7. **COM misuse on shared thread pool + blocked worker** — `settings/src/thumbnail.rs:21-24`, `settings/src/view.rs:162,167-177`.
   - `CoInitializeEx(COINIT_MULTITHREADED)` + `CoUninitialize()` runs per thumbnail inside GPUI's shared `background_executor()` pool with no `Drop` guard (`RPC_E_CHANGED_MODE` handling itself is safe — see Section 3.2). Move to a dedicated STA worker.
   - `view.rs:167` spawns `std::thread::spawn` *inside* `background_executor().spawn(...)` and blocks the pool worker on `.join()` while the dialog stays open.
   - `view.rs:162` passes `GetActiveWindow()` (can be `NULL`, producing an unowned modal dialog).
   - Minor: `GetObjectW` (`thumbnail.rs:48`) and `GetDC` (`thumbnail.rs:71`) returns are unchecked.
8. **`Snapshot::read()` blocks UI thread on startup & hammers disk every 500 ms** — `settings/src/view.rs:31,65,75`, `settings/src/link.rs:61`.
   Runs synchronously in `View::new` and polls unconditionally even when minimized/unfocused (SMB/OneDrive/HDD spin-up and battery drain).
9. **Drag-and-drop bugs** — `settings/src/view.rs:218-229,658-663`.
   `drag_over` highlights even when `!self.ready()`, then `dropped()` silently ignores it. Only `paths.paths().first()` is used (extra files vanish). Any extension (`.txt`, `.jpg`, `.gif`, `.exe`) is sent as `COPY_VIDEO` with no window error.

**Low**
10. **`start()` timeout & crash blindness** (`settings/src/link.rs:107-122`) — polls only 3 s (`30 × 100 ms`, too short for cold AV/SmartScreen scans) and never calls `child.try_wait()`.
11. **`notices.py` license bugs & CWD path** (`settings/notices.py:22-24,41`) — see Section 5.5 #11–12.
12. **Minor guards**:
    - `settings/src/main.rs:56`: `screen.height - px(24.)` can drop below `window_min_size` height `400 px` (`main.rs:62`) on 1280×720@200% (`336 px`).
    - `settings/src/main.rs:78`: startup/GPU failure calls `cx.quit()` with no `MessageBoxW` or log.
    - `settings/Cargo.toml:9` / `settings/src/main.rs:90`: `driver` feature comment says "Debug builds only" without `#[cfg(not(debug_assertions))] compile_error!`.
    - `settings/src/link.rs:157`: `wide.len() * 2` skips `COPY_MAX_BYTES` check before sending.
    - `settings/src/link.rs:91,124-126`: `Command::run` skips checking `Link::Ready`; `FindWindowW` skips PID/version check.
    - `settings/src/thumbnail.rs:27`: stores GDI BGRA bytes inside `image::RgbaImage` (relies on undocumented GPUI invariant).

**UX, Keyboard, Accessibility & Code Structure Improvements (if keeping GPUI temporarily)**:
- Thumbnails (`view.rs:116-152,406-440`): parallel/prioritized queue (one slow UNC file starves hero); reuse/downscale `640x360` hero instead of extracting twice; retry failed `None` entries; key cache by `(path, mtime, size)`; keep `self.clips` while switching folders; show active clip beyond `MAX_CLIPS = 60`; add horizontal scrollbar/arrows/wheel-scroll/auto-scroll; distinguish loading vs failed; log errors; align `dialog.rs:41-44` (`*.*`) with `playlist.rs:5`.
- Errors & state: error banner sits at top of scrolled page (off-screen when clicking lower sections); `status_text()` (`view.rs:235-256`) collapses `locked`/`disconnected`/`display off`/unknown into one string; `picked()` (`view.rs:209`) silently no-ops on duplicate app and renders/removes duplicate `config.ini` entries unevenly; no confirmation on `Use this frame`/`Restore mine`; no About / version / Open log / Open config / Exit Sundown actions; Win32 title `"Sundown settings"` (`main.rs:34`) vs header `"Sundown"` (`view.rs:646`); respect Windows High Contrast.
- Keyboard & a11y: zero keyboard shortcuts (`Esc`, `Ctrl+W`, `Ctrl+O`, `Space`, arrows, `F5`); 60 clip Tab stops (needs roving tabindex); no live/alert roles on status/error banner; `interval` dropdown (`view.rs:442`) lacks `accessibility_label`; `clip()` (`view.rs:362`) omits `"(current)"`.
- Layout & perf: at `560 px` min width, hero leaves `204 px` for text/buttons and `row()` (`view.rs:759`) squeezes labels to `~206 px`. `self.now != now` (`view.rs:88`) triggers full re-render and O(N²) `clips.retain` (`view.rs:121`) whenever `status.last_app` changes on every focus switch.

---

### 5.5 Installer, Build, Licensing, Docs & Repo Hygiene

**Installer (`install.ps1`)**
1. **[HIGH] Self-copy destroys running state** (`install.ps1:7,15-19,43-52`) — unzipping into `%LOCALAPPDATA%\Programs\Sundown` and running `install.ps1` stops Sundown, then throws `"Cannot overwrite the item with itself"` under `$ErrorActionPreference = 'Stop'`.
2. **[HIGH] Unchecked `--stop` exit code** (`install.ps1:19,29,33,39`) — omits `-PassThru` / `ExitCode` check; continues into `Copy-Item -Force` or silent `Remove-Item -Recurse -ErrorAction SilentlyContinue` even after the 10 s timeout (`app/src/main.rs:342`).
3. **[HIGH] Destructive-before-validate ordering** (`install.ps1:15-52`) — kills Sundown/Lull and deletes `Lull` Run key (`:31`) / shortcut before checking source binaries exist.
4. **[HIGH] Single-instance collision with portable/dev copies** (`install.ps1:15-19,67`, `app/src/main.rs:56,220,318`) — `$exe --stop` kills whoever owns `SundownControl`; fresh install while a portable copy runs hits `Local\Sundown.Instance` and opens the portable copy's settings instead of launching the installed exe.
5. **[MEDIUM] `Start-Process $exe` leaks caller's working directory** (`install.ps1:67`) — missing `-WorkingDirectory $dir` locks the unzipped Downloads folder.
6. **[MEDIUM] Lull -> Sundown migration gaps** (`install.ps1:25-34`, `app/src/config.rs:65-79`, `app/src/still.rs:55-62`) — gating cleanup on `Test-Path $oldExe` (`:25`) leaves orphaned `Lull` Run key, shortcut, and directory when `lull.exe` is missing or portable. `import_old()` swallows copy errors and skips `still-*.png`. (`%APPDATA%\Lull` still exists on this PC.)
7. **[MEDIUM] Uninstall incompleteness** (`install.ps1:36-41,52`) — does not restore `original_wallpaper`, omits Add/Remove Programs (`HKCU\...\Uninstall\Sundown`), and never copies/removes Sundown's own MIT `LICENSE` (required for `sundown.exe`).
8. **[MEDIUM] Missing `PATH` registration for 0.4.0 CLI** (`install.ps1`, `README.md:62-71`, `app/README.md:27-35`) — verified `$env:PATH` has no `Sundown` entry on this PC, so bare `sundown.exe --status | Out-Host` fails in fresh terminals.
9. **[LOW] MOTW not cleared** (`install.ps1:45-52`) — does not run `Unblock-File` (note: only clears `Zone.Identifier`; SmartScreen reputation still needs signing).
10. **[LOW] Stale header comment** (`install.ps1:1-5`) — doesn't document repo-build fallback (`:48-49`).

**Build, Workspace & Licensing**
11. **[HIGH] 12 of 292 crates missing license text in `THIRD-PARTY-NOTICES.md`** (`settings/notices.py:21-29,41-42`) — missing from `## License texts`:
    `accesskit 0.24.1`, `accesskit_consumer 0.38.0`, `accesskit_windows 0.34.0`, `gpui-kit 1.1.0`, `lyon_geom 1.0.20`, `lyon_path 1.0.19`, `mac 0.1.1`, `profiling 1.0.18`, `rust-i18n-support 4.2.4`, `seahash 4.1.0`, `svg_fmt 0.4.5`, `taffy 0.16.1`.
    `notices.py` prints `no text in package:` instead of failing (upstream tarballs likely omit license files).
12. **[MEDIUM] `notices.py` fragile SPDX & path handling** (`settings/notices.py:13,21-24,41`) — `mit = "MIT" in ...` substring matching would drop secondary license text on conjunctive `MIT AND ...` expressions and matches `MIT-0`; line 24 omits `bsd`; `root.iterdir()` skips subdirectories (e.g., `licenses/`); `Path("../THIRD-PARTY-NOTICES.md")` is CWD-relative; header line 33 omits transitive `windows-*` crates in `app/Cargo.lock`.
13. **[MEDIUM] Fragile `#[path = ...]` sharing across disconnected crates** (`settings/src/main.rs:6-18`) — 8 `#[allow(dead_code)]` suppressions (`settings/src/main.rs:7,14,17`, `app/src/dialog.rs:51`, `app/src/config.rs:66,72`, `app/src/protocol.rs:31,33`), compiles shared files twice under separate lockfiles (41 vs 838 crates), separate `windows` features (32 vs 11; only `Win32_UI_Input_KeyboardAndMouse` unique to `settings`), and separate toolchains (`1.98.1` vs `1.100.1`). Also compiles write-only helpers (`set_autostart`, `import_old`) into `settings`.
14. **[MEDIUM] Unenforced MSRV & unused direct dep** (`app/Cargo.toml:3-11`, `README.md:130`) — omits `rust-version = "1.88"` despite using 1.88 `let`-chains (`dialog.rs:74`, `log.rs:14`, `main.rs:340`). `windows-core = "0.62.2"` is never imported directly anywhere in `app/src/*.rs` (only `windows::core::*`).
15. **[MEDIUM] Missing `RT_MANIFEST` in `sundown.exe`** (`app/build.rs:1-7`, `app/assets/sundown.rc:1-29`) — no `supportedOS` (Win 10/11), `longPathAware`, `PerMonitorV2`, or Common Controls v6 manifest.
16. **[LOW] 4-way hardcoded version strings & no `--version`** (`app/Cargo.toml:3`, `settings/Cargo.toml:3`, `app/assets/sundown.rc:6-7,17,22`, `settings/sundown-settings.rc:6-7,17,22`).

**Docs & Hygiene**
17. **[MEDIUM] Misleading binary size headline** (`README.md:19,146-149`) — touts `"0.5 MB Rust program"` without disclosing `sundown-settings.exe` is **12,316,672 B (11.75 MiB — 24.9× larger)**. Folder table omits `LICENSE`, `THIRD-PARTY-NOTICES.md`, `install.ps1`, `clips/`, `app/assets/`.
18. **[MEDIUM] Stale binary sizes, memory claims & Lull references** — `app/README.md:113-128` omits 0.4.0 sizes (shows 0.2.0 `427,520` B and 0.1.1 `361,472` B); `docs/scene-web-procedural-research.md:5,110` says `309 KB` and unused `windows-core`; `docs/prototype-results.md:25` says `245 KiB`; `README.md:105` cites v0.1 memory and pre-0.1 power; `docs/plan-0.2.md` and `docs/plan-0.3.md` still say `Lull`/`lull.exe`/`LullControl`; `docs/README.md:3` ambiguously says `"until 0.3.0"` (0.3.0 *was* Lull, renamed in 0.4.0).
19. **[MEDIUM] Roaming vs Local AppData contradiction** (`docs/research.md:72` vs `app/src/config.rs:62`, `app/README.md:56`) — stores machine-local absolute paths, `wallpaper.log`, and 1080p `still-*.png` in `%APPDATA%` (Roaming).
20. **[LOW] Minor repo hygiene**:
    - Private skill name `"rust-builds"` leaked in public `app/README.md:13`.
    - `trial/pacing.ps1:2` hardcodes IST `+5.5` offset note; `trial/compare.ps1:31-35` and `trial/power.ps1:20-23` reference gitignored local binaries; `trial/` contains superseded runs (`PrototypeFrameB-engine.log` with no JSONs, `FeatherWall/2/3`, `Lively/2/3/4`).
    - `.gitignore:15-17` omits `*.mov`, `*.wmv`, `*.m4v` (all supported by `playlist.rs:5`). No `.gitattributes` for CRLF/LF. `app/.gitignore` and `settings/.gitignore` duplicate root `.gitignore:2`.
    - `app/README.md:5` omits build-dep `embed-resource = "3"`; Source table (`:97-111`) omits `settings/src/icons.rs`, `notices.py`, `rust-toolchain.toml`, `build.rs`, `.rc`, `app/assets/*`.
    - `app/assets/sundown.png` (10.3 KB) is unused in README; pin Pillow in `make_icon.py` via PEP 723 metadata.
    - `docs/images/` is 876.9 KB RGBA PNGs (`settings-light.png` 288 KB, `settings-dark.png` 280 KB) — lossless/WebP trims ~50%.
    - Consolidate the 4 overlapping `Not tested` sections in `app/README.md:128,142,163,182-196` into one compatibility/test matrix.

---

## 6. Tactical Optimizations, CI/CD & Automated Testing Plan

### 6.1 Performance & Reliability Quick Wins
- **Coverage walk (`desktop.rs:273-330`)**: use a stack `[u16; 64]` buffer instead of allocating two heap `String`s per window, check `IsWindowVisible` first, replace `Uncovered` strip subtraction with sweep-line rectangle union, add stack buffer + `> 1024` retry in `process_name` (`desktop.rs:393`), read `GetWindowTextLengthW` before alloc in `status_text` (`main.rs:297`).
- **Fullscreen & UWP rules**: check `SHQueryUserNotificationState` (`QUNS_RUNNING_D3D_FULL_SCREEN`, `QUNS_PRESENTATION_MODE`). Resolve real UWP app identity inside `applicationframehost.exe` via `EnumChildWindows` (`Windows.UI.Core.CoreWindow` different PID) -> `QueryFullProcessImageNameW` or `PKEY_AppUserModel_ID`. Expand `app.rs:787-796` shell exclusions (`searchhost.exe`, `startmenuexperiencehost.exe`, `shellexperiencehost.exe`, `textinputhost.exe`, `lockapp.exe`). Optionally make the 95% coverage threshold configurable (20 px komorebi gaps can drop below 95%).
- **D3D/MediaPlayer (`frame_server.rs`)**: gate `sink.trim()` to `Player::release()` only (avoid dumping driver pools on `replace()` or `Player::drop()`); clear `self.video = None` in `FrameSink::detach()` (`:702-708`); benchmark removing `SetRealTimePlayback(true)` (`:249`); test `SetMaximumFrameLatency(1)`. Move `still.rs` WIC PNG encoding off the UI thread (4K raw = 24.9 MB, blocks ~0.5–2 s).
- **Config, Playlist & Logs**: strip UTF-8 BOM, reject UTF-16 with warning, call `sync_all()` + `MoveFileExW(MOVEFILE_WRITE_THROUGH)` + sharing-violation retry + unique temp filename, back up corrupt files to `config.ini.bad`, normalize paths case-insensitively with slash normalization, check `StartupApproved\Run` + target exe path, sort playlists via `StrCmpLogicalW`, return `io::Result<Vec<PathBuf>>` from `playlist::videos()`, reset `playlist_failures` on first presented frame, cache directory listing by mtime / `ReadDirectoryChangesW`, rotate `wallpaper.log` -> `wallpaper.prev.log` at ~2 MB, add ISO-8601 date/PID/level/version, install `std::panic::set_hook`.
- **Packaging**: embed `PerMonitorV2` + `supportedOS` + `longPathAware` + ComCtl32 v6 `RT_MANIFEST`, generate `VERSIONINFO` from `CARGO_PKG_VERSION` in `build.rs`, add `--version`, rebuild tray icons on `WM_DPICHANGED`, handle `NIN_KEYSELECT`.

### 6.2 CI/CD Blueprint (No `.github/` Exists Today)
Add `.github/workflows/ci.yml` on `windows-latest` with `Swatinem/rust-cache`:
1. `cargo fmt --check`, `cargo clippy --locked -- -D warnings`, `cargo test --locked` (offloads cold builds from the 16 GB laptop).
2. Sandboxed `install.ps1` verification test.
3. `python settings/notices.py --check` (modified to exit non-zero on missing license texts and verify `app/Cargo.lock`).
4. `dependabot.yml` + `cargo-deny` / `cargo-audit` (critical if `settings/` stays on 838 crates).
5. Tagged release workflow producing zip, `LICENSE`, `THIRD-PARTY-NOTICES.md`, `SHA256SUMS.txt`, and GitHub Artifact Attestations.

### 6.3 4-Part Automated Test Plan (Closing the 16+ Untested Items)
1. **Pure unit suite (headless state machine + fake clock/renderer)**: 20 s release, 750 ms reopen debounce, `DeviceLost` 1/min rate limit and epoch race, 2 s seek-hold fallback, timed playlist interval, manual-pause precedence, `unsaved_video` / `Config::load()` failure.
2. **`windows-latest` CLI/IPC integration test**: synthetic `ffmpeg -f lavfi` MP4s (`640x360` and `1280x720` to test swap-chain rebuild, plus audio-only failure) covering `--status`, `--folder`, `--next`, `--every`, `--pause`, `--resume`, `--stop`, exit codes `0`/`1`/`2`, and modal-deferred `--stop`.
3. **Sandboxed `install.ps1` test**: temp `LOCALAPPDATA`/`APPDATA`, spaces in path, self-copy guard, portable-copy collision, `-Uninstall` with active still, Lull migration without `lull.exe`.
4. **Shell/recovery harness**: synthetic `TaskbarCreated`, `WM_DISPLAYCHANGE`, `WM_POWERBROADCAST`, `WM_WTSSESSION_CHANGE`, opt-in real Explorer restart script, and fault-injection hook for device-lost recovery.

---

## 7. Drastic / Architectural Recommendations

### 7.1 Replace GPUI in `sundown-settings.exe` (Highest-ROI Bet)

GPUI (`gpui-kit = "=1.1.0"`) is heavily disproportionate for one settings screen with ~9 controls: it drives **95.3%** of the lockfile (838 vs 41 crates), **96.1%** of release binary size (12.32 MB vs 0.49 MB), **~90%** of cold build time (12 m 16 s vs 60–95 s), **108 MB RAM** (74 MB private), the **Rust `1.100.1` toolchain split**, **99%+ of the 260 KB `THIRD-PARTY-NOTICES.md`**, all **12 missing license texts**, and the hardcoded `"Zed::Window"` hack.

| Option | Exe Size / RAM (est.) | Cold Build | Trade-offs |
| --- | --- | --- | --- |
| **Native Win32 (ComCtl32 v6 / Direct2D+DWrite+WIC)**, separate exe in workspace | ~0.7–1 MB / ~15–20 MB | < 60 s | Zero extra deps, reuses `app`'s 41-crate lockfile & Rust `1.88+`, instant open, native High Contrast/UIA/keyboard/scrollbars, kills 260 KB notices + `"Zed::Window"`. Costs ~800–1,200 LOC Win32 boilerplate. |
| **In-process Win32 UI thread inside `sundown.exe`** | ~0.7 MB total / +~10 MB open | < 60 s, 1 binary | Same benefits + eliminates ALL settings-to-app IPC, `config.ini` polling races, `Local\Sundown.Settings` mutex, and `SundownControl` spoofing. Destroy HWND on close to free UI memory. Keep thumbnails off playback thread. |
| **WebView2 (inbox Win11 Edge) + thin Rust host + HTML/CSS/JS** | ~0.5–2 MB / ~60–150 MB (Edge helpers) | ~15–30 s | Easy responsive layout, ARIA, keyboard nav, CSS theming, drag-drop, tiny notices; reusable if web/shader browsing is added later. **Does not save RAM** while open. Requires strict CSP. |
| **egui (`eframe`)** | ~4–8 MB / ~30–60 MB | ~2–3 min | Lighter than GPUI, pure Rust; non-native look, still carries GPU/font deps. |
| **Slint** | ~5–10 MB / ~25–50 MB | ~2–4 min | Clean DSL + AccessKit; adds custom DSL and license review (GPLv3 or attribution). |
| **Iced** | ~8–15 MB / ~40–80 MB | ~4–8 min | Elm model, pure Rust; still heavy `wgpu`/text deps — poor ROI vs GPUI. |
| **WinUI 3 / Windows App SDK** | 60–100 MB self-contained / ~60–120 MB | Heavy MSBuild/XAML | Best native Win11 look/Mica/UIA; leaves Rust, massive deployment weight. |

**Recommendation**: Replace GPUI with **native Win32 + Direct2D/WIC** — either as an in-process UI thread (minimal complexity, 1 binary) or a separate exe inside a Cargo workspace (strict process isolation). Consider WebView2 only if Workshop/web wallpaper browsing becomes a committed goal.

### 7.2 Delete Legacy `player.rs` (< 1 hour)
`Renderer::MediaEngine` lost every benchmark (`17.1–39.8%` CPU vs `11.9–12.8%`, `+90 MiB` shared GPU memory), lacks cover-fit, capture, kept-frame release, and device-lost recovery, and is untested in `app/`. Move the 18-line `create_device()` helper (`player.rs:207-225`) into `frame_server.rs` and delete 339 LOC plus `--media-engine`. (Git history and `trial/` preserve it.)

### 7.3 Per-User Named-Pipe JSON-RPC IPC + `sundown.com` CLI Shim + Workspace
*(Applies to both CLI and Settings if keeping 2 exes; CLI only if Settings moves in-process.)*
- Replace `FindWindowW` + window-title encoding + `WM_COMMAND` + `WM_COPYDATA` with a per-user DACL'd named pipe (`\\.\pipe\Sundown.<sid>`, `PIPE_REJECT_REMOTE_CLIENTS`, versioned JSON messages, push status subscriptions).
- Eliminates spoofing, UIPI confusion, `MODAL` races, title truncation, toggle races, 500 ms `read_dir`/title polling, and silent `.gif`/empty-folder failures.
- Pair with a tiny console-subsystem shim (`sundown.com` or `sundown-cli.exe`) so PowerShell, `cmd.exe`, and bash get real synchronous stdout/stderr/exit codes without `| Out-Host`.
- Collapse `#[path = ...]` into a proper Cargo workspace with a `sundown-common` crate (single `Cargo.lock`, unified `windows` features, no `#[allow(dead_code)]` hacks, shared tests). Effort: ~1–2 days (~250–350 LOC).

### 7.4 Pure Sans-IO State Machine (`sundown-core`)
Extract `State + Event -> (State, Vec<Effect>)` with an explicit `Clock` boundary from `app.rs` (939 LOC). Enables fast headless and property/fuzz tests over `Lock`, `Cover`, `Release`, `Reopen`, `DeviceLost`, `MediaFailed`, `unsaved_video`, and playlists. Zero runtime overhead. Effort: ~1 day.

### 7.5 Event-Driven Pause Engine (`SetWinEventHook`)
Replace the unconditional 250 ms `EnumWindows` timer (14,400 walks/hr) with out-of-context `SetWinEventHook` (`EVENT_SYSTEM_FOREGROUND`, `MINIMIZESTART/END`, `OBJECT_LOCATIONCHANGE`/`CREATE`/`DESTROY`/`SHOW`/`HIDE`/`CLOAKED`/`UNCLOAKED`, `MOVESIZEEND`) coalesced through one 100–150 ms debounce timer + rare fallback (5–10 s). Near-zero background wakeups when idle or in a maximized app. Effort: ~1–2 days.

### 7.6 Multi-Monitor Host + Shared-Device Fan-Out + Per-Monitor `still.rs`
Co-design:
- `desktop.rs`: `DesktopHost` managing one `SundownDesktopHost` HWND and `Uncovered` coverage check per `HMONITOR` (`EnumDisplayMonitors`), plus optional probe supporting classic sibling-`WorkerW` alongside Win11 24H2+ raised desktop.
- `frame_server.rs`: `SharedDevice` (`ID3D11Device` + `IDCompositionDevice`) + `Vec<MonitorOutput>` (per-monitor child HWND, `SetClip`, swap chain, `cover_fit`, independent pause/release). Decode once and copy to N monitors for identical clips.
- `still.rs`: `GetMonitorDevicePathAt` + per-monitor `SetWallpaper(monitor_id, ...)`.
Effort: 4–7 days. Lifts Sundown's #1 user-facing limitation (`README.md:153`).

### 7.7 Replace INI with Versioned JSON/TOML (Optional)
Eliminates BOM, quoting, escaping, newline-injection, and `;`-collision issues; cleanly supports multi-monitor configs, per-monitor playlists, shuffle/seed, and `video_elapsed` persistence. Trade-off: adds ~50–100 KB binary and ~5 s compile if using `serde_json`, or ~200 LOC if zero-dep.

### 7.8 Signed Releases + `winget` (Replace Zip + `install.ps1`)
Apply for **SignPath Foundation** (free OSS Authenticode signing) or Azure Trusted Signing to eliminate SmartScreen friction. Publish a **winget** manifest (handles install, upgrade, uninstall, ARP, and `PATH` without `-ExecutionPolicy Bypass`). Retire Lull migration code after v0.5.0.

### 7.9 Conditional (Profile First): `IMFSourceReader` + `ID3D11VideoProcessor` & Extras
- **`IMFSourceReader` (DXVA/D3D11) + `ID3D11VideoProcessor`**: directly targets the +90 MB mid-clip resume penalty (~180–271 MB -> target ~40–70 MB), removes `CopyFrameToVideoSurface` double-hop, crops *before* scaling/conversion, enables **NV12 swap chains** for MPO hardware overlay scan-out (62.5% less VRAM/bandwidth), unlocks **HDR/10-bit P010** (`IDXGIOutput6::GetDesc1()` + `SetColorSpace1`), FPS capping on battery, and exact paused-frame capture.
  - *Cost/Risk*: 600–1,200 LOC of `unsafe` COM/MF code (codec quirks, B-frames, VFR, rotation, colorimetry, software fallback). **Gate**: run `VMMap`/`WPA` profiling first and spike in `trial/` before committing (1–2 weeks).
- **Drop D3D11 device on long pause**: snapshot once into a GDI DIB (~6–8 MB RAM) in a static child window to cut paused private RAM from ~44 MB down toward ~6–8 MB. Risk: transition flash on raised desktop, ~30–80 ms re-init. Effort: 2–3 days.
- **HLSL shaders / `SwapChainOutput` trait**: define a thin trait over the D3D11/DComp host to support HLSL pixel shaders (and Lanczos/bicubic scaling), animated GIF/APNG/WebP via WIC, and optional out-of-process `WebView2` — build HLSL before WebView2/Live2D.
- **Competitive moat**: with Microsoft exploring native Windows 11 motion wallpapers (`docs/research.md:45-47`), Sundown's durable edge is ultra-low RAM/CPU with decoder release, tiling-WM coverage (komorebi), per-app rules, and clean CLI scripting. Protect that core instead of chasing Wallpaper Engine bloat.

---

## 8. Prioritized Roadmap

### Top 10 Small / High-ROI Fixes (Days, Not Weeks)
1. Fix `DeviceLost` generation race + reset `FrameSink.broken` in `attach()`; stop calling `lose_device()` on non-DXGI errors, guard `(0, 0)` `natural_size`, check `Commit()`/`capture()` DXGI removal, add backoff & clear `device_reopened`.
2. Fix IPC reply handling (`settings/src/link.rs:94` check `Some(1)`), guard `WM_COPYDATA` with `MODAL`, switch `view.rs:290` to `ID_PAUSE_ON`/`ID_RESUME`, add poll generation counter in `view.rs`, reject `.gif`/empty dirs synchronously in `run_text_command`.
3. Fix `config.rs` persistence (`sync_all` + `MOVEFILE_WRITE_THROUGH` + retry + unique temp + never wipe `video=` when `Config::load()` fails) and `app.rs` partial commits (`Event::Video`/`Event::Playlist` + `opened()` timing).
4. Fix `install.ps1` (validate source first, block self-copy, check `--stop` exit code, add `-WorkingDirectory`, copy `LICENSE`, fix Lull cleanup without `lull.exe`, add `PATH` / ARP / wallpaper restore).
5. Fix `still.rs` same-ms self-delete, case-insensitive `is_still`, partial-failure backup loss, and `frame_server.rs:594-597` `capture()` preconditions + stale-size race.
6. Fix `cover_proc` early stop on unrelated `WorkerW` + `SIMPLEREGION` check + stack `[u16; 64]` buffer.
7. Fix `tray.rs:159-162` null `bits` check & initialized `mask`, `shutdown()` borrow handling (`main.rs:489`), `panic::set_hook` logging, and `log.rs` rotation.
8. Fix `thumbnail.rs` (drop `SIIGBF_BIGGERSIZEOK` or downscale, `checked_mul`, RAII COM guard) and `settings` `GetWindowTextW` fixed buffer.
9. Delete `player.rs` (move `create_device()` into `frame_server.rs`), remove unused `windows-core` dep in `app/Cargo.toml`, add `rust-version = "1.88"`, `RT_MANIFEST`, missing `.gitignore` extensions, and disclose `sundown-settings.exe` size in `README.md`.
10. Add GitHub Actions CI (`windows-latest`: `fmt`, `clippy -D warnings`, `test --locked`, sandboxed `install.ps1`, `notices.py --check` failing on the 12 missing license texts).

### Top 5 Drastic / Architectural Bets (Ranked by Payoff / Effort)
1. **Replace GPUI in `sundown-settings.exe` with native Win32 (ComCtl32 v6 / Direct2D+WIC)** (separate exe or in-process UI thread).
2. **Named-pipe JSON-RPC IPC + `sundown.com` CLI shim** (+ `sundown-common` workspace crate if keeping 2 exes).
3. **Pure Sans-IO state machine (`app.rs`) + fake-clock test suite**.
4. **Event-driven pause engine (`SetWinEventHook`) + multi-monitor host/fan-out**.
5. **Signed releases + `winget`** (and *later*, only after `VMMap`/`WPA` profiling: `IMFSourceReader` + `ID3D11VideoProcessor` spike).

### Suggested Phase Sequence

| Phase | Timeframe | Goal |
| --- | --- | --- |
| Phase 1 — Stabilize | 1–3 days | Quick fixes #1–#9 (kills every P0/P1 reliability, data-loss, and UB bug) |
| Phase 2 — Foundation & CI | 3–5 days | Quick fix #10 + Sans-IO state machine + fake-clock tests + synthetic `ffmpeg` CLI tests + config schema cleanup |
| Phase 3 — Simplify & Ship | 1–2 weeks | Replace GPUI with native Win32/Direct2D + Named Pipe/`sundown.com` + SignPath/`winget` + `SetWinEventHook` |
| Phase 4 — Differentiate | Later | Multi-monitor + profile/spike `IMFSourceReader` (NV12 MPO, crop-before-copy, HDR) + optional HLSL shaders |

---

## 9. Practical Notes for the Next Agent

- **Local PC build constraints** (16 GB RAM, 8C/12T, shared 512 GB SSD): run **one Cargo build at a time**, pass `--locked -j 4`, keep `target/` warm (never `cargo clean`), and avoid triggering a cold `settings/` rebuild unless replacing or modifying GPUI.
- **Check `settings/src/main.rs:6-18`** before editing `app/src/{config,dialog,playlist,protocol}.rs`: those four files compile into both crates via `#[path]`.
- **Do not run `sundown.exe` directly expecting inline output** in PowerShell: it is a GUI-subsystem binary without `AttachConsole` (use `| Out-Host` and check `$LASTEXITCODE`).
- **Stale cleanup candidate** (ask the user before deleting): `prototype/target` (0.50 GB) and renamed `lull*`/`live-wallpaper*` artifacts inside `app/target` and `settings/target`.
- **Unverified items worth checking first when fixing**: whether GPUI frees atlas textures on `Arc<RenderImage>` drop (`settings/src/view.rs`), and `VMMap`/`WPA` profiling of the +90 MB mid-clip resume allocation (`app/src/frame_server.rs`).
