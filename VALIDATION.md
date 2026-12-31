# Bookscreen 0.2.0 verification

30 December 2026. Controllers were two Apple silicon Macs, one Intel Mac and an x86-64 Ubuntu host. Targets were the three Macs running Apple Screen Sharing. The configured non-loopback endpoints were direct tailnet addresses. SSH was used to deploy and start the checks. The client opens its desktop connection directly.

## End-to-end checks

- All 12 combinations of controller and target returned Apple login type 30, the expected desktop name, CLI status and a PNG via the same profile through MCP stdio. The test then disconnected. Cold status in the last run ranged from 3.16 to 11.73 seconds. A separate earlier connection to Relaybook took 32 seconds. The first-frame timeout is 40 seconds, excluding credential resolution.
- The local Mac and Linux controller each found the large label “Orbit Test 729” in a temporary AppKit window on Forgebook. The app recorded a click and verified the literal text “Abc123!” including case and punctuation. No protected dialogs were used. Input delivery on every other pairing remains untested.
- A two-frame PNG stream and a cropped frame were checked in memory. The Python client exercised a crop and repeated captures. The shared socket expires after three minutes of inactivity.
- T3 reported the new stdio registration enabled on each controller. The tests exercised the executable directly and did not launch a new T3 conversation. Previously opened conversations may retain old tool listings.
- macOS used Vision fast recognition. Linux used Tesseract. Confidence differs by implementation. A moving target, duplicate label or unreadable frame can still require visual inspection.

## Regression checks

Six product tests, 94 transport tests and 14 previous integration tests passed on Forgebook. Clippy passed with warnings denied on the product. The CLI help, offline MCP discovery, quality checks and live verification commands are described in [the README](README.md).

## Luna follow-up — 31 December 2026

The independent review covered commit 9950ad2. It identified early worker exits and unbounded text waits. A separate inspection found that a connection waiting longer than its idle threshold could request a second full frame immediately after receiving the first. Regression tests cover a delayed socket, an early exit, a slow credential helper, a stalled recognition process and a delayed first frame.

Two pairs of Forgebook loopback runs compared the installed CLI against a release build with the new Vision path. Each session ran seven full-screen searches for a missing label. Excluding the first search of each session left 12 samples per build. The combined median was 152.5 ms before and 121.45 ms after. Individual runs varied and the desktop was live. These measurements do not imply an improvement in login latency. Both Vision paths returned identical text, centers and confidence on a synthetic two-label image.

An intentionally oversized Unix socket path reproduced a pre-bind worker failure. Wall time dropped from 3.28 seconds to 28 ms on one Mac. The 1Password lookup happens after binding. An early-exit check cannot address slow authentication.

Linux still uses PNG input for Tesseract. Binary PPM produced identical test labels but did not improve the measured live search time. Text wait timeouts cancel the OCR process instead of waiting for it to finish.
