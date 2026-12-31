# T3OS desktop extension

The production configuration keeps two trust boundaries. T3OS owns the private Linux desktop. The separate `macdeskctl` MCP server controls shared Mac consoles. The native T3OS desktop registration can have an automatic approval policy, so never enable remote actions on it.

## Production

On a T3OS machine with the stock desktop module, Python 3, Pillow, Tesseract and English language data, install `desktop.py` and `visual.py` in the same directory. The T3 environment's `desktop` command is `/usr/bin/python3` with arguments `/absolute/path/to/desktop.py` and `--linux-only`. The command deliberately rejects the host field. T3OS's own installer, system files, private-screen daemon and native provider configs remain untouched. Outside T3, the base desktop server remains available with its original features.

The second server, `macdeskctl mcp`, takes an explicit Mac profile per operation. The Mac needs Screen Sharing only. See the [controller instructions](../README.md). A Linux controller without T3OS can run this server on its own.

| Capability | Local T3OS desktop | Shared Mac |
| --- | --- | --- |
| Screen and session | Thread-private DISPLAY, local shell integration and spectator link | Existing shared Mac console, host, scale and dimensions |
| Observe | Full screen, PNG crop, pixel change wait | Same, plus resolution control |
| Input | Click, move, drag, X11 keys, type, both scroll axes | Similar, Mac chords one at a time and vertical scroll only |
| Low-level | Key down/up and pointer button mask via xdotool | Same operations via Screen Sharing |
| Text | Local Tesseract lines, find, click, wait for presence or absence | Controller-side Tesseract on Linux or Vision on Mac |
| OS integration | windows, launch, open_url, per-screen download paths | Unavailable over standard Screen Sharing. No remote shell fallback |
| Wait | Simple sleep or visual condition | Visual condition |
| Lifetime | T3OS space lifecycle | Profile connection expires after three minutes idle |

Coordinates always refer to the full default screenshot. Add the reported Linux crop origin before input. Follow the scale mapping for a Mac crop. OCR results are estimates. Exact text clicks reject ambiguous or low-confidence lines and recheck nearby pixels. Use a fresh screenshot to confirm the result. Linux local input is serialized per adapter. Overlap returns busy. A running native tool can only stop promptly if that T3OS release supports cancellation.

## Optional mixed mode

For an isolated, explicitly authorized MCP client, `python3 t3os/desktop.py --mac studio` offers one catalog with mandatory host selection on every call. Use `host=linux` for T3OS, or a listed profile for the Mac. This mode is not deployed under the T3OS desktop name. Each Mac operation calls the native CLI's JSON API, which uses the same persistent session as MCP. Cancelling a request stops the disposable caller. With no flags the adapter hands control to the original desktop server.

## Verification

Run `python3 -m unittest discover -s tests -p test_t3os.py` for contract checks. On T3OS, use a disposable display for each of the following. Never target a shared display. The optional mixed-mode smoke test takes a Mac profile after the script name and performs a real, read-only remote check. Warn about the sharing indicator first.

```sh
for test in smoke race vision_smoke; do
  xvfb-run -a -n 451 -s '-screen 0 1440x900x24 -nolisten tcp' sh -c "MACDESKCTL_TEST_DISPLAY=\$DISPLAY python3 t3os/$test.py"
done
```

The original 0.0.8 test split a 200-character string 7/193 across two terminals after an overlapping click. The extension rejected the click and delivered 200/0 on four machines. The tests cover isolated X11, not concurrent human input or a fresh provider session. Upstream [also worked on the focus race](https://github.com/pingdotgg/t3os/pull/346). The adapter uses an internal module interface. Repeat the checks after T3OS upgrades.

Run `python3 t3os/private_smoke.py` on the installed controller to verify a newly allocated private display. It starts with a cold region capture, checks DISPLAY and visual waits, and rejects Mac routing under the Linux-only server. T3OS reclaims the disposable private space on its normal schedule.
