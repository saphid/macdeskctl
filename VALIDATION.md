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
