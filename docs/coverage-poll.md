# Coverage poll or window events?

28 December 2026 · Windows 11 build 26300 · i5-12450H (12 threads), 1920×1080 at 144 Hz · on AC, Balanced · komorebi 0.1.41 (`Cloak`) · code copied from `13e0e54`

**Decision: keep the 250 ms poll.** It costs about 0.16% of one core (0.013% of the CPU). Events would save at most about 0.1% of one core, cost more than the poll while a window moves, and still need a poll.

## Method

The bench used a copy of `covered()` with a counter and a "never stop early" switch. CPU time is thread cycles divided by a calibrated constant rate, so it does not depend on clock speed. A paced run uses `SetTimer` and a message loop, like the app. The PC was in use, with other agents and Cargo builds running. Expect noise between runs.

There were 283-296 top-level windows, 26-29 of them visible. Two states occurred: one window covers the desktop (the walk stops after 23 windows), and two tiles cover it together (the second tile is window 185).

## One `covered()` call, µs

| Run | Calls | Windows walked | Wall median / p95 | CPU median / p95 |
|---|---:|---:|---:|---:|
| Tight | 5,000 | 23 | 61 / 113 | 61 / 102 |
| Tight | 5,000 | 186 | 121 / 284 | 120 / 217 |
| Every 250 ms | 177 | 22-25 | 352 / 790 | 303 / 449 |
| Every 250 ms | 176 | 185 | 395 / 868 | 333 / 582 |
| Every 250 ms, never stops early | 156 | 187 | 357 / 823 | 304 / 476 |
| Every 1000 ms | 45 | 185 | 374 / 837 | 329 / 493 |

A paced call costs 3-5 times a tight call. The number of windows then matters little.

## Share of one core

| Design | CPU | Wakeups |
|---|---:|---|
| Poll, 250 ms | 0.15-0.17% | 3.9 timer ticks/s, 17-23 context switches/s |
| Poll, 1000 ms | 0.047% | 1.0 timer tick/s, 5 context switches/s |
| Events, count and filter only | 0.015-0.039% | 6-21 context switches/s |
| Events, one `covered()` 250 ms after a burst starts | 0.039-0.058% | 10-23 context switches/s |
| Same, 100 ms (one run) | 0.065% | 23 context switches/s |
| Events + 1000 ms fallback poll (sum, not measured) | about 0.09-0.11% | |

`context switches/s` counts every switch to the bench thread, also after a wait or preemption inside a call. The timer ticks are the poll's own wakeups.

## Events delivered

- **Normal use, two 50 s runs:** 10.8/s and 1.5/s in total, of which 1.5/s and 1.3/s for top-level windows. Most of the rest was SHOW and HIDE for objects that are not windows. The busiest second had 48.
- **A test window moved at 144 Hz, 12 s runs:** 144/s, all LOCATIONCHANGE. Cost: 0.69% of one core to count and filter, 0.74% with a 250 ms delay, 0.98% with 100 ms. That is 4-6 times the poll.
- The cost to the moving process did not change by more than the noise: 617 µs mean per move without hooks, 577-729 µs with them.
- One real change of the answer occurred during the runs. A 50 ms poll saw it at 5.75 s. The event runs saw it at 5.79 s (100 ms delay) and 5.90 s (250 ms delay).

## What events miss

Tested on the bench's own window. All of these can change the answer:

| Change | Event |
|---|---|
| Layered alpha 255 ↔ 128 | none |
| WS_EX_TRANSPARENT, TOOLWINDOW, NOACTIVATE added or removed | none |
| Window region set or cleared | LOCATIONCHANGE |
| Cloak, uncloak (`DWMWA_CLOAK`) | CLOAKED, UNCLOAKED |
| Minimize, restore | LOCATIONCHANGE and MINIMIZESTART / MINIMIZEEND |
| Show, hide, destroy | SHOW, HIDE (destroy sends HIDE first) |
| Z-order only | REORDER on the parent, not in the proposed set. It does not change which area the windows hide together. |

So transparent and layered windows need a fallback poll. The app's tick also does work that has no window event: `Desktop::is_alive()`, playlist rotation, and `REOPEN_POLLS`, which counts ticks. All three would need a new timer.

## Not measured

- An idle PC. Input was at most 1 s old in nearly every run.
- komorebi workspace switches and virtual desktops. Only one virtual desktop exists, and a switch would change open windows. CLOAKED and UNCLOAKED did arrive in normal use (0.06/s each), but the bench did not record which program caused them.
- A drag by hand. The test window used `SetWindowPos` from another process.
- Power, and whether 4 ticks/s keep the CPU out of deep sleep states.
- Windows of elevated programs.

## Side finding: 0.4.0 plays under tiled windows

The installed Sundown 0.4.0 used 14.4% of one core (45 s) while this copy of `covered()` said "covered" in 45 of 45 samples. 0.4.0 stops the walk at any `WorkerW`. Explorer and others keep hidden ones; the first was window 81, above the second tile at 185. `13e0e54` skips hidden ones, so that commit fixes it. This costs about 90 times more than the poll. Check it again when 0.4.1 is installed.
