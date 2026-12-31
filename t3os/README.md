# Experimental T3OS desktop adapter

This local experiment extends the installed T3OS desktop server in one Python process. It leaves the system copy, agent configuration and private-screen service alone. Upstream [contribution guidelines](https://github.com/pingdotgg/t3os/blob/7c88770/CONTRIBUTING.md) exclude unsolicited features.

Run on a T3OS controller with Macdeskctl on PATH and named Mac profiles already configured. The stdio command is `python3 t3os/desktop.py --mac studio --mac mini`. Each flag explicitly allows one profile. With no flags, the command runs the installed desktop server unchanged. Use one desktop server per agent. Running a second copy can create a second Linux screen.

| Call | No host | With an allowed host |
|---|---|---|
| screen_info, screenshot | T3OS private or shared Linux display | Shared Mac console and screen-space PNG |
| click, move, drag, type_text, key, scroll | Native X11 tools | Macdeskctl, one chord at a time and vertical scroll only |
| wait | Local pause | Same local pause |
| windows, launch, open_url | Native X11 and Linux process management | Explicit error, no local execution |

For example, `screenshot({})` observes Linux. `screenshot({"host":"studio"})` observes the Mac. Every Mac call needs an explicit host, including follow-up input. Omitting it always means Linux. Unknown profiles and unsupported Mac actions fail closed. T3OS's 1440 × 900 label, private display, shell environment, spectator link and 30-minute cleanup apply only to Linux. Use actual Mac screenshot dimensions. Macdeskctl's richer OCR, crop and session tools remain available separately.

The adapter calls T3OS's installed Python module for Linux operations. It starts Macdeskctl MCP lazily and forwards cancellation for Mac calls. It rejects concurrent local input in this process so a click cannot redirect a running type_text. It cannot block other processes or the person at the keyboard. The module API is internal. Test against each new T3OS release before opting in. This is not installed by the Macdeskctl installer.

## Tests

Run the contract tests with `python3 -m unittest discover -s tests -p test_t3os.py`. On T3OS, with Xvfb, xauth, xterm and Openbox, use disposable displays for the integration tests. The smoke test accepts an optional real Mac profile for a read-only screenshot and identity check. Warn about the sharing indicator first. Replace studio with a configured test Mac or leave it off for Linux only.

```sh
xvfb-run -a -n 451 -s '-screen 0 1440x900x24 -nolisten tcp' sh -c 'MACDESKCTL_TEST_DISPLAY=$DISPLAY python3 t3os/smoke.py studio'
xvfb-run -a -n 451 -s '-screen 0 1440x900x24 -nolisten tcp' sh -c 'MACDESKCTL_TEST_DISPLAY=$DISPLAY python3 t3os/race.py'
```

On a T3OS 0.0.8 host with local changes, overlapping a 200-character input and a click in another terminal split the input 7/193. Both original calls returned ok. The adapter rejected the click and delivered 200/0. See the [upstream work on this issue](https://github.com/pingdotgg/t3os/pull/346). This fixture uses a separate Xvfb display via T3OS_DISPLAY. It does not exercise private-space provisioning or an installed T3 agent. A separate live AppKit fixture on the Mac confirmed one click and exact mixed-case typing from Linux. No macOS helper is needed for the connection. The fixture only measures results.
