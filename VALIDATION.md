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

## Connection and model evidence — 31 December 2026

A temporary instrumented build measured process start, credential lookup, TCP, protocol negotiation, login, initialization and first framebuffer receipt. It recorded times and dimensions only. The production build contains no tracing of credentials or screen contents. Clients used the existing profiles and connections were closed between trials.

**Cold start**. On the two faster Macs, resolving the credential usually took about two seconds. The new path overlaps that operation with TCP setup and the Apple-only public greeting and login type selection. It does not cache secrets or change the cryptographic exchange. Refusal fails closed. A mock peer test verifies that negotiation occurs while lookup is pending and that a failed lookup transmits no login response.

The following times are CLI start to successful status in seconds, measured on Forgebook. Order per target was old, new, new, old, old, new. Both candidates had the same display and keychain settings. Live screen content and load were uncontrolled.

| Target | Before | After | Median change |
| --- | --- | --- | --- |
| Forgebook loopback | 4.424, 3.628, 3.797 | 3.727, 3.298, 3.665 | 3.797 to 3.665 |
| Corebook | 5.806, 4.202, 4.581 | 4.170, 4.443, 3.667 | 4.581 to 4.170 |

This small sample supports a modest improvement. It does not establish a precise fleet-wide percentage. On Relaybook, one baseline was 29.73 s, including 24.75 s from the initial frame request to the first applied frame. Two diagnostic runs timed out in negotiation. The new build connected in 27.23 s once. Relaybook reported a CPU speed limit of 25%. There is no reliable before/after comparison there.

**Protocol experiments**. Changing preferred encoding order did not give consistent evidence of a win. A diagnostic 320 × 180 initial request got a roughly 322 × 182 update on Forgebook and Corebook. On Corebook the data read stage fell from 842 ms to 13 ms in one comparison, but the server still took 754 ms to start sending it. A partial frame is not a desktop overview. Production still waits for the full initial screen. Shrinking a preview reduces the model payload and does not reduce that initial network transfer.

**Progressive disclosure**. On the same test area (410 × 70 in default screenshot pixels), four observations per mode with the first excluded gave the following results. Each pair compares a full screen with one small region, so the region answers a narrower question.

| Controller | Full OCR median / JSON bytes | Region median / JSON bytes |
| --- | --- | --- |
| Forgebook | 114 ms / 4555 | 33 ms / 166 |
| lxso1 | 1146 ms / 6157 | 173 ms / 388 |

A Forgebook 768-pixel preview was about 198 KB versus 663 KB for the default PNG. PNG bytes are not model token counts. In separate blind image-view trials on one synthetic table, Neon and Opus 5.6 both read the target row at 384 pixels but expressed uncertainty about digits. Both read it clearly at 768 pixels and from a narrow crop. Neon estimated the 768-pixel button center about nine pixels above its actual position. This is a practical starting point, not a universal model benchmark. Live stdio MCP tests on Mac and Linux verified the 20-tool catalog, a 768-pixel preview and crop OCR coordinates. No live desktop input was sent.

### Follow-up after the Neon protocol review

The final build exposes authenticated metadata as soon as the initial frame request is in flight. Status reports frame readiness explicitly. A resize announcement alone cannot mark the session ready, and a same-size announcement no longer clears a valid framebuffer. Input and capture retain a separate first-frame gate. A refused cold dial fails early. A regression fixture separates metadata and display delivery and simulates a gap between monitors. An intermediate implementation that required every pixel of a multi-monitor bounding box to be painted timed out on Corebook. It was rejected.

Cold status and first preview now measure **different things**. These medians are from three fresh sessions per target from Forgebook. The earlier comparison in this file isolates the overlap change. The samples below compare the original build to both changes combined. They were taken at different times, so ordinary server variation is included. Preview is the elapsed time through reading a PNG capped at 768 pixels, including status, measured in two CLI invocations.

| Target | Old status | Final status | Old preview | Final preview |
| --- | ---: | ---: | ---: | ---: |
| Forgebook | 3.797 s | 2.578 s | 3.834 s | 3.478 s |
| Corebook | 4.581 s | 2.462 s | 4.627 s | 3.678 s |

Final status / preview pairs in seconds were 2.684 / 3.728, 2.578 / 3.474 and 2.419 / 3.478 for Forgebook. For Corebook they were 2.570 / 3.716, 2.214 / 3.392 and 2.462 / 3.678. Relaybook returned status at 6.87 s and a PNG at 17.831 s once. The image contents were not inspected. This is not a reliable performance baseline for Relaybook.
