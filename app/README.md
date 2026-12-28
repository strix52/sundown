# Sundown tray app: build notes and test log

Status 2026-12-28: the source is at 0.5.0. It replaces the GPUI settings window with a native one ([why](../docs/settings-window.md)). 0.4.1 put the code that both programs use in [`../shared`](../shared), removed the Media Engine renderer, and changed how Sundown handles unreadable settings, missing videos and failed commands. 0.4.0 renamed the app from Lull to Sundown and added the commands for scripts. 0.3.0 added the settings window ([../settings](../settings), [plan](../docs/plan-0.3.md)) and a short delay before a released decoder opens again. 0.2.0 added the reboot fix, the kept clip position, the playlist, app rules, the still wallpaper and coverage by tiled windows. 0.2.0 was never released on its own, so 0.3.0 contains both. For what was tested, and what was not, see [Tested](#tested).

This is the minimal product built from the native prototype ([results](../docs/prototype-results.md)). It plays one video as the desktop wallpaper, behind the desktop icons. It uses one process, a tray icon, and no UI framework. The settings window is a separate program. Its only direct dependencies are the `windows` crate and `sundown-shared`, which itself needs only `windows`.

## Build

```powershell
cd app
cargo build --release
```

The binary is `target\release\sundown.exe`. On the owner's PC, follow the `rust-builds` skill: keep `target` warm, run one Cargo build at a time, and add `--locked -j 4`.

There are three crates, and each has its own `Cargo.lock`: `shared`, `app` and `settings`. Cargo builds `shared` as part of the other two. Run the checks in each folder:

```powershell
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```

`.github/workflows/ci.yml` runs the same checks for pull requests and for pushes to `main`.

First build on the owner's i5-12450H laptop: 60-95 s for `sundown.exe`, and 48 s for `sundown-settings.exe`.

## Release

1. Set the new version in `app/Cargo.toml`, `settings/Cargo.toml`, `app/assets/sundown.rc` and `settings/sundown-settings.rc`. Each `.rc` file has it four times.
2. Build once, so that the `Cargo.lock` files get the new version. Commit them too.
3. Push a tag such as `v0.5.0`.

`.github/workflows/release.yml` stops if the tag and the four files differ. Then it builds both programs and makes a draft release with the zip and `SHA256SUMS.txt`. Write the release notes and publish the draft by hand. The exe files are not signed.

## Run

```powershell
sundown.exe                     # start with the saved video, or idle
sundown.exe D:\videos\loop.mp4  # start with this video; save it once it opens
sundown.exe --folder D:\videos    # play the videos of a folder in turn
sundown.exe --next               # next video of the folder
sundown.exe --every 60           # change every 10, 30, 60 or 1440 minutes; 0 = never
sundown.exe --pause              # pause until --resume
sundown.exe --resume
sundown.exe --status | Out-Host  # state, pause reason, video, folder and timer
sundown.exe --stop              # exit the running instance
```

Scripts and agents should use these commands instead of the window. They control the running instance and need one: without it they exit with code 1. Exit codes: 0 done, 1 failed or not running, 2 wrong usage. Errors go to stderr. `--status` prints `state`, `reason`, `video`, `folder` and `every` as `key=value` lines. `state=paused` with `reason=covered` is normal while windows hide the desktop. PowerShell does not wait for `sundown.exe`, because it is a windowed program: pipe it (`| Out-Host`) to get the text and `$LASTEXITCODE`.

A command waits for the running instance to handle it, at most 5 s. These errors all give exit code 1:

| Message | Meaning |
| --- | --- |
| `the running instance is busy; close its menu or dialog and try again` | The tray menu or a file chooser is open, or the app is in the middle of other work. The command is dropped, not queued. |
| `the running instance could not do it; see wallpaper.log` | The command ran and failed, for example because the settings could not be saved. |
| `the running instance did not answer` | No answer within 5 s, or the instance ended. |
| `cannot read config.ini: …` | `--status` and `--next` read this file themselves. |

`--folder` and `--next` read the folder before they send the command. They fail if it cannot be read, if it has no videos, or if `--next` finds no other video.

Only one instance runs. A second launch with a video path sends the path to the running instance, which then plays it. If the file does not exist, the running instance shows a balloon and keeps its current video, and the second launch exits with code 1. A second launch with no path opens the settings window if `sundown-settings.exe` is next to `sundown.exe`. A first start with no saved video opens it too. `--stop` closes the running instance and waits up to 10 s for it to exit. It exits with code 1 when that takes longer. It also exits with code 1 when no instance runs.

## Tray icon

- Left-click: pause or resume. With no video, or after a failure, left-click opens the file chooser.
- While the menu or the file chooser is open, more tray clicks are ignored, and commands from a terminal or the settings window get the answer "busy". An exit request (`--stop`) that arrives then waits until the menu or chooser closes.
- Right-click menu: **Open Sundown** (only with `sundown-settings.exe` next to the app), **Choose video…**, **Pause** / **Resume**, **Playlist**, **Pause while using**, **Use this frame as Windows wallpaper**, **Restore my wallpaper** (only while there is one to restore), **Pause on Energy Saver**, **Start with Windows**, **Exit**.
- The menu commands also arrive as `WM_COMMAND` on the `SundownControl` window. The live tests post them there. The ids are the `ID_*` constants in `../shared/src/protocol.rs`, and a few in `src/main.rs` that only the menu uses. The settings window sends the same messages.
- Icon colors: orange = playing, blue = paused, gray = idle (no video, failed, or waiting for the desktop).
- The tooltip shows the state and one pause reason, for example `Paused (covered)`.

**Pause on Energy Saver** is off by default. When it is off, Energy Saver and Battery Saver do not pause playback. The app still tracks both saver states, so turning the option on pauses at once if a saver is on. The choice is saved as `pause_on_energy_saver`.

**Start with Windows** writes the value `Sundown` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Clearing the checkbox deletes the value.

## Config

The app keeps its settings in `%APPDATA%\Sundown\config.ini`. It writes the file when you change a setting from the menu and when a new video opens. A new video is saved only after the player opens it, so a missing or broken path is never saved. While windows cover the desktop, nothing opens: a video chosen then is saved when the desktop shows again, and is lost if Sundown stops before that. A hand-written parser reads it. It ignores unknown keys and lines that start with `#`, `;` or `[`. The next save drops them. This includes the `renderer` key of 0.4.0 and older.

A save writes `config.ini.tmp` and then replaces `config.ini` with it. So a crash leaves the old file or the new one. If a save fails, the app shows a balloon with the reason.

If `config.ini` exists but cannot be read, for example because it is not UTF-8 or another program holds it, the app tries again for at least 2 s. Then it starts with the default settings and shows a balloon. It tries the file again every 5 s and before each change, and uses it as soon as it can be read. If a change comes first, the app renames the file to `config.ini.bad` (then `config.ini.bad2`, and so on) before it writes a new `config.ini`. If the rename fails, the app saves nothing.

| Key | Values | Default |
| --- | --- | --- |
| `video` | Full path to a video file | none (idle) |
| `paused` | `true` / `false` (manual pause only) | `false` |
| `pause_on_energy_saver` | `true` / `false` (`1` / `0` also read) | `false` |
| `pause_apps` | Exe names separated by `;`, any case | none |
| `playlist` | Full path to a folder | none (off) |
| `playlist_minutes` | Minutes between videos; `0` = only by hand | `30` |
| `original_wallpaper`, `original_position` | Written by **Use this frame as Windows wallpaper**, for the restore | none, `4` (fill) |

The log is `%APPDATA%\Sundown\wallpaper.log`. Each start makes a new one and keeps the log of the run before as `wallpaper.old.log`. The first lines give the date and the version. A crash in Rust code (a panic) writes a line that starts with `Crash:`. The log also goes to stderr.

## Behavior

- **Renderer.** The renderer is the WinRT `MediaPlayer` in frame-server mode. It copies each frame into a DXGI swap chain and shows it through DirectComposition. The video always fills the display (cover fit): the app keeps the aspect ratio and crops the overflow. The swap chain is never larger than the video, so a 4K video on a 1080p display is scaled down before the copy.
- **Desktop host.** Before it attaches, the app sends `0x052C` to `Progman`. Explorer then draws the stock wallpaper in its own `WorkerW`, below the app's window. Without it, after a reboot, Explorer can paint over the video while the log says "Playing". If that `WorkerW` goes away later, the app attaches again. If it cannot attach, it tries again at the next 250 ms check, then after 0.5 s. Each later wait is twice as long, up to 10 s. The log shows only the first failure of a series. The waits start over after a display change, an Explorer restart, or 30 s without a failure. The wallpaper is a child window of `Progman`, below the desktop icons. Until the first frame is shown, the window is transparent. So the stock wallpaper shows instead of black.
- **Pause reasons.** The app pauses when any of these is true: manual pause, session locked, session disconnected, display off, Battery Saver or Energy Saver on (only with **Pause on Energy Saver** checked), the desktop covered by windows, or a program from `pause_apps` in front. Session and power changes arrive as window messages (`WTSRegisterSessionNotification`, `GUID_CONSOLE_DISPLAY_STATE`, `GUID_POWER_SAVING_STATUS`, `GUID_ENERGY_SAVER_STATUS`). With the option on, any Energy Saver status other than 0 (off) pauses. Both savers show as `energy saver` in the tooltip. Notifications that arrive during startup are applied before the first open.
- **Coverage.** Every 250 ms, one `EnumWindows` pass walks the top-level windows from the top of the Z-order down to the visible `Progman` / `WorkerW`. The desktop counts as covered when the windows together hide at least 95% of the primary work area, so tiled windows count. Overlaps count once. The pass skips hidden, minimized, cloaked, tool, no-activate and click-through windows, the taskbar, and windows with a custom region. A layered window counts only when it is opaque: per-pixel alpha, color-key and partly transparent windows do not count. So a maximized window still pauses playback when the taskbar or the desktop has focus. The check runs only while nothing else pauses the video. Each check also looks for a program from `pause_apps` in front. That happens at once too when another window comes to the front (`EVENT_SYSTEM_FOREGROUND`).
- **Release.** After 20 s paused, for any reason, the app closes the decoder (the `MediaPlayer`) and trims the graphics device. The wallpaper window, the DirectComposition tree and the swap chain stay, so the paused frame stays on screen. The log shows the position and the process memory. On resume, a new decoder starts at the saved position and presents into the same swap chain. It holds back frames until the seek completes (at most 2 s), so resume looks like a plain unpause. A released decoder opens again only after about 750 ms uncovered, so a switch between two full workspaces does not start it. If the new decoder reports a different video size, the app builds a new swap chain and shows it after its first frame.
- **New video.** The current frame stays on screen until the new video presents its first frame. The wallpaper window is kept.
- **Full teardown.** The window is cleared (stock wallpaper) only on Exit, failure, a lost graphics device, Explorer restart, a desktop host change, and a display change. The next open continues at the saved position. A new video, and an open after a failure, start at 0.
- **Playlist.** The folder is read again at each change. The videos play in name order, with numbers by value, so `clip 2` comes before `clip 10`. Upper and lower case in paths do not matter. If the folder cannot be read at a timed change, the current video stays and the app tries again after a full interval. A timed change happens only during playback, and it does not clear a manual pause. **Next video** and a new choice do. A file that fails is skipped; when every file fails in a row, the app shows the failure. A video from another folder turns the playlist off.
- **Still wallpaper.** The frame is copied to its own texture, because a flip-discard swap chain cannot be read back. It is saved as `%APPDATA%\Sundown\still-<ms>.png` and set through `IDesktopWallpaper`. The command is gray while the decoder is released. **Restore my wallpaper** does nothing to a wallpaper you chose yourself since then.
- **GIF.** The app refuses `.gif` with a balloon. `MediaPlayer` fails to open them.
- **Explorer restart.** On `TaskbarCreated`, the app adds the tray icon again and attaches a new wallpaper window.
- **Failure.** If the video is missing, does not open, or has no video track (audio only), the app shows one balloon and leaves the stock wallpaper visible. It tries again by itself only for a missing video (see below). `--status` then prints `state=failed`.
- **Missing video.** If the file is not there when the app opens it, for example on a drive that connects late, the app looks for it again after 10 s. Each later wait is twice as long, up to 5 min. When the file is back, it plays. A new choice ends the search. With a playlist, the app first tries the other videos.
- **Lost graphics device.** If the frame server cannot build its swap chain, or a copy or present fails with `DXGI_ERROR_DEVICE_REMOVED`, `_RESET` or `_HUNG`, the app drops the player and opens it again on a new device. It does this at most once per minute. A second loss within a minute is a failure (see above).
- **Exit.** Exit removes the wallpaper window. The stock wallpaper is back at once.

## Source

| File | Purpose |
| --- | --- |
| `src/main.rs` | Single instance, arguments, answers to commands, hidden control window, tray menu, message loop |
| `src/app.rs` | State, and what each event does to the player, the settings and the tray |
| `src/policy.rs` | Decisions without a window, clock or player: pause reasons, reopen delay, attach waits, next step |
| `src/frame_server.rs` | WinRT `MediaPlayer` frame server: long-lived display part (swap chain, DirectComposition) and a decoder that can be released; cover fit |
| `src/desktop.rs` | Desktop host window, coverage check, program in front |
| `src/still.rs` | Set and restore the Windows wallpaper, PNG writer |
| `src/tray.rs` | Tray icon, drawn icons, balloon |
| `src/log.rs` | Log file and crash line |
| `../shared/src/protocol.rs` | Command ids, answers and status text |
| `../shared/src/client.rs` | Finds the running instance, reads its status, sends commands and waits for the answer |
| `../shared/src/config.rs` | Config file and Start with Windows |
| `../shared/src/playlist.rs` | Videos in a folder, their order, and the next one |
| `../shared/src/dialog.rs` | File, folder and program chooser |
| `../settings/src/main.rs` | Settings window: single instance, start |
| `../settings/src/window.rs` | The Win32 window and its messages |
| `../settings/src/app.rs` | State of the window, mouse and keyboard, and what each control does |
| `../settings/src/page.rs` | Layout: which controls there are, and where |
| `../settings/src/paint.rs`, `theme.rs` | Drawing with Direct2D, and the light, dark and high contrast colors |
| `../settings/src/link.rs` | What Sundown reports, and the commands to it |
| `../settings/src/work.rs` | Background threads for reads, commands and thumbnails |
| `../settings/src/thumbnail.rs` | Video thumbnails from Windows, cut to the size of the tile |
| `../settings/src/drop.rs` | Drop a video or a folder on the window |
| `../settings/src/uia.rs` | Controls for screen readers (UI Automation) |
| `../settings/examples/fake_sundown.rs` | A stand-in for Sundown, for tests of the window with the `driver` feature |

## Tested

### 0.5.0, 2026-12-28

Same PC and display. `cargo fmt --check` and clippy are clean in all three crates. The unit tests pass: 22 in `app`, 13 in `shared` and 23 in `settings`. A script operated the release build of the native settings window through UI Automation and the mouse, with the release build of `sundown.exe` and its own `APPDATA`.

| Check | Result |
| --- | --- |
| Start Sundown without `sundown.exe` next to the window | An error line. It went away when Sundown started. |
| Pause, Resume, Next, Energy Saver switch | Each one changed `config.ini` and the window. |
| Start with Windows, off and on | The Run value was removed, then written again. |
| Use this frame, Restore mine | The Windows wallpaper changed and came back, each in about 0.6 seconds. |
| Change the Windows theme while the window is open | The window changed to light and back to dark. |
| Drag from Explorer | A video and a folder were taken. A text file was refused. |
| `config.ini` locked or broken | An error line. A window that opened during the lock hid the settings, and showed them once the lock was gone. |
| UI Automation | Focus on request worked. No focus was reported while another window was in front. A held tile stayed the same video after a file was added before it. |
| Memory | 26 MB private with small folders. |

Not tested: a real sign-in, a screen reader, a high contrast theme, more than one display.

### 0.4.1, 2026-12-28

Same PC and display. `cargo fmt --check` and clippy are clean in all three crates. The unit tests pass: 22 in `app`, 13 in `shared` and 2 in `settings`. The commands ran against the release build with its own `APPDATA`.

| Check | Result |
| --- | --- |
| `install.ps1` over a running 0.4.0, `-Uninstall`, then install with `-Autostart` | Exit code 0 each time. `config.ini` did not change. The uninstall left no program file, shortcut or Run value. |
| Windows cover the desktop | 0.4.1 pauses with `reason=covered`. 0.4.0 kept playing under tiled windows and used 14.4% of one core. |
| A video that is missing at the start | `state=failed`. It played by itself within 11 seconds after the file came back. |
| `--next` with a broken video in the folder | It was skipped. With one video in the folder: exit code 1. |
| A chosen video that cannot play | `state=failed`. `config.ini` kept the earlier video, folder and pause. If that save fails, it is done again at exit. |
| `config.ini` locked by another program at the start | Read again and used after the lock was gone. A video or pause chosen during the lock was kept. |
| `config.ini` with broken text | Set aside as `config.ini.bad`, and a new file was written. |
| A save that fails | Exit code 1, and an error line in the settings window. |
| A command while the tray menu is open | Exit code 1, "busy". |
| Still wallpaper, set and restored by another program | Done in 0.3 seconds. With a failed save, the Windows wallpaper did not change. |
| Settings window at 560, 720 and 1160 pixels, light and dark | 3, 4 and 7 columns. Scroll, Show more, Pause, Resume, Next and Start Sundown work. |

Not tested: a lost graphics device, an Explorer restart, a drive that disappears during playback, a real sign-in, more than one display.

### 0.4.0, 2026-12-22

Same PC and display. `cargo fmt --check` and clippy are clean in both crates, and all 21 unit tests of `app` pass. The commands ran against the installed release build while windows covered the desktop.

| Check | Result |
| --- | --- |
| `install.ps1` over a running Lull 0.3.0 | Lull stopped. Its folder, Start menu shortcut and Run value were removed. Sundown started with the same settings and kept the sign-in choice. `%APPDATA%\Lull` stayed. |
| `--folder`, `--next`, `--every 10`, a video path | Exit code 0. `--status` showed the change. |
| `--pause`, `--resume` | `reason=manual`, then `reason=covered`. |
| `--every 7`, `--bogus` | Exit code 2, with the usage text. |
| A folder or video that does not exist | Exit code 1. The current video stayed. |
| `--stop`, then `--status` | Exit code 0, then 1. |

Not tested: a real sign-in with the new Run value, an Explorer restart, a timed playlist change.

### 0.3.0, 2026-12-22

One 1920x1080 display at 125%, with komorebi. `cargo fmt --check` and clippy are clean in both crates. All 19 unit tests of `app` pass. The settings window has no unit tests; most of its controls were operated through the GPUI Kit driver in a dev build.

| Check | Result |
| --- | --- |
| Open the window from the installed copy | It floats. komorebi does not tile it. |
| Open time and memory | 0.2-0.3 s warm, 1.8 s the first time. 108 MB working set, 74 MB private. |
| Close | The process ended 3 of 3 times. |
| Maximize | The client area is exactly the work area (1920x1035). The whole page fits, in two columns. |
| Small window | A scrollbar shows that there is more below. |
| Playlist interval | "Every hour" saved `playlist_minutes=60`. |
| App rule, add and remove | `pause_apps` changed in `config.ini` both times. |
| Sundown not running | The window says so and shows a Start button. The button was not pressed. |
| 1, 2, 3 and 4 tiled windows | All paused playback. |
| Drag a video onto the window | It plays (tested by hand by the owner). |
| Drag a folder onto the window | The playlist starts (tested by hand by the owner). |

Released without a recorded test: the file and folder choosers from the window, "Use this frame" from the window, keyboard focus, a timed playlist change, an Explorer restart.

### 0.2.0, 2026-12-22

One 1920x1080 display at 125%, on an empty komorebi workspace, about 1.5 minutes in total. Menu commands were posted as `WM_COMMAND`. `cargo fmt --check` and clippy are clean, and all 17 unit tests pass. The binary is 427,520 bytes.

| Check | Result |
| --- | --- |
| Before: 0.1.1, running since a reboot | `Progman` had no `WorkerW` child. This is the state in which Explorer paints over the video. |
| 0.2.0 attached | `WorkerW` sits below `SundownDesktopHost`. Two screenshots 1 s apart show the clip moving. |
| Two `WM_DISPLAYCHANGE` messages in a row | The clip continued at 1.68 s of a 5.33 s loop, not at 0. |
| Use this frame, then restore | A 1920x1080 PNG that matches the screen. The original wallpaper and its position came back. |
| Next video, with a broken file next in the list | Skipped; the next good file played 1.8 s after the click. |
| App rule for a program in front that covers little | `Paused (app rule)`, and playback again when it closed. |
| `.gif` | Without the check, `MediaPlayer` failed to open it. With it, the app refused it and kept its video. |
| Exit from the menu | The stock wallpaper came back. |
| Real reboot, started from the Run key | The clip plays on screen (confirmed by the owner). `WorkerW` sits below `SundownDesktopHost`. |

Not tested: an Explorer restart with 0.2.0, a timed playlist change, the new menus and folder chooser on screen.

### 0.1.x, 2026-12-18

Release binary: 361,472 bytes (0.1.1, with the icon and version resource). `cargo fmt --check` and `cargo clippy --release -- -D warnings` are clean. `cargo test` runs 13 unit tests (config parsing, cover-fit math, coverage area math, seek target, time conversion, swap-chain rebuild check). All pass.

Live test of the kept-frame release, 2026-12-18, one 1920x1080 display, frame-server renderer, `clips\anime-lake-pagoda.mp4`. Other windows were minimized. A borderless opaque test window over the primary screen covered the desktop, and closing it uncovered the desktop. (After `UndoMinimizeALL()`, komorebi tiled the windows side by side, so no single window covered 95%.)

| Check | Result |
| --- | --- |
| Play | First frame 0.56 s after start. Working set 179 MB, private 181 MB. |
| Cover | `Paused (covered)` at once. |
| Release, 20 s later | `Released decoder at 5.77 s; last frame kept`. Working set 70 MB, private 44 MB. No `Frame server cleared the window` line. |
| Uncover | `Reopening decoder`, then `Frame server resumed at 5.77 s` 0.45 s later. No clear in between. |
| Two release cycles in a row | 70 MB / 44 MB, then 71 MB / 48 MB released. No growth. |
| Second launch with `clips\rain-cozy-cabin.mp4` while playing | Exit code 0. `new decoder presents into the kept swap chain`. No clear. Working set 187 MB. |
| `--stop` | `Frame server cleared the window` only here. No process left. |

Memory found during this test:

- Without `IDXGIDevice3::Trim` after closing the decoder, release kept 138 MB, because the kept D3D device held driver memory. With the trim it keeps 70 MB (the old full release reached about 40 MB, with the device gone too).
- After a resume at a saved position, playback uses about 271 MB, not 180 MB. Any start that is not at 0 costs about 90 MB more: `PlaybackSession.Position` set before or after open, after the first frame, with real-time playback off, and `MediaPlaybackItem.CreateWithStartTime` all gave the same result. The extra memory stays after the loop wraps to 0. It does not grow over more cycles, and CPU use is the same. A resume from 0 (no seek) uses 181 MB. The next release frees it again.

Live smoke test after the review fixes, 2026-12-18, one 1920x1080 display, frame-server renderer:

| Check | Result |
| --- | --- |
| Start with `trial\test-1080p30.mp4` (release build) | Paused at once with `energy saver`: the test PC had Energy Saver on (`GUID_ENERGY_SAVER_STATUS` nonzero, `EnergySaverState=1`). The video was not saved to the config, because it never opened. |
| Same start, with Energy Saver ignored (temporary test build) | Paused with `covered`: a komorebi-tiled window filled the work area. It was not a maximized foreground-only case, so this exercised the new Z-order walk. |
| Same start, with Energy Saver and coverage ignored (temporary test build) | Opened in 0.15 s. First frame presented 0.39 s after start. The config was saved after the open. |
| Second launch with a missing file | The running instance logged `Video not found, ignored`, kept playing, and did not change the config. The second launch exited with code 1. |
| `--stop` | Exit code 0. No process left. |

The two temporary builds changed one line each and were thrown away. The source was restored before the final build.

Then the **Pause on Energy Saver** option was added (default off). Live test with the release build, Energy Saver still on:

| Check | Result |
| --- | --- |
| Start with `trial\test-1080p30.mp4`, default config | Paused with `covered` (tiled window). After `Shell.Application.MinimizeAll()`, it opened and presented the first frame in 0.33 s. After `UndoMinimizeALL()`, it paused with `covered` again. The config was saved with `pause_on_energy_saver=false`. |
| `pause_on_energy_saver=true` set in the config, restart | Paused with `energy saver` at startup, with no new saver notification needed. |
| `--stop` (both runs) | Exit code 0. No process left. |

Earlier smoke test of the first version (same display): pause and resume, release after 20 s paused (working set from about 178 MB to 40 MB, when release still cleared the window), cover fit of a 1440x1080 clip, and a second `--stop` with exit code 1.

Not tested:

- The tray menu (including the **Pause on Energy Saver** checkbox toggle at run time), the file chooser, the balloon on screen, and the tray icon colors. The click guard during the menu or chooser, and the deferred `--stop`.
- **Start with Windows** (not turned on, per the test rules).
- Session lock, remote disconnect, display off, and Battery Saver. Energy Saver going off and on while running.
- The lost-device reopen (needs a GPU reset or driver update) and the audio-only failure.
- A new video of a different size (swap-chain rebuild while the old frame shows), and a size change on resume.
- The 2 s hold fallback when no seek completes.
- Coverage with a maximized window and the taskbar focused. The Z-order walk was seen to pause playback, but not in this exact case.
- Explorer restart (`TaskbarCreated`).
- The Media Engine renderer in this app.
- Multiple displays, DPI other than the test display, and long runs.
- Power use. The benchmark in `trial\` measures the prototype, not this app.

## Known limits

- A new video is saved when the player opens it. A file that opens but then fails later (for example a decode error) can still be saved.
- The app plays on the primary display only.
- The app assumes the session is unlocked when it starts.
- A resume at a saved position costs about 90 MB more while playing (see Tested).
- The app looks again only for a video that is missing when it opens it. A file that goes away during playback, or that does not decode, is a failure until you choose a video or restart Sundown.
- A command that gets the answer "busy" is lost. Send it again.
- Only one old log and one unreadable config file are kept.
- App rules compare exe names. Store apps that run in a shared frame all show as `applicationframehost.exe`.
