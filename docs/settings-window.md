# The settings window: GPUI, WebView2 or native

Decided on 2026-12-28 for 0.5.0. The settings window of 0.3.0 to 0.4.1 used GPUI. Two prototypes with the same controls were built to replace it: one with WebView2, and one with plain Win32 and Direct2D. The native one won.

| | GPUI (0.4.1) | WebView2 | Native (0.5.0) |
| --- | --- | --- | --- |
| Memory while open, private | 74 MB | 162 MB with its Edge processes | 23 to 29 MB |
| Program file | 12.3 MB | not compared | 0.54 MB |
| Packages in `Cargo.lock` | 838 | not compared | 42 |
| First release build | 12 min 16 s | not compared | 48 s |
| Rust version | exactly 1.100.1 | any from 1.88 | any from 1.88 |

The GPUI memory was measured with 0.3.0. The native range covers a small test folder and a real video library.

WebView2 was dropped because it needs more memory than GPUI.

The cost of the native window is about 4,500 lines of our own code. Layout, drawing, keyboard focus and screen reader support came with GPUI, and are now in [`../settings/src`](../settings/src).
