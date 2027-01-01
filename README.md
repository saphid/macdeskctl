# Macdeskctl

One macOS or Linux executable for operating a Mac with built-in Screen Sharing. The target needs a reachable Screen Sharing endpoint and an authorized Mac account. No target helper, SSH server, Accessibility grant, legacy VNC password or agent runtime is required.

## Start here

Build with Rust 1.93+ and a system linker. macOS builds also use the Xcode command line tools. Linux OCR needs the optional `tesseract-ocr` package. All other Linux commands work without OCR.

```sh
cargo build --release --locked
./install
macdeskctl --help
```

### Upgrading from Bookscreen

The command, Rust crate, Python module and MCP server are now named `macdeskctl`. The installer redirects a managed `bookscreen` v1 launcher to the new binary. Existing Python imports still work. Update your MCP registration to run `macdeskctl mcp`. Sessions reconnect on first use.

The client reads `~/.config/bookscreen/hosts.json` only when `~/.config/macdeskctl/hosts.json` is absent. Profiles are never merged. `MACDESKCTL_HOST` takes precedence over `BOOKSCREEN_HOST`.

### Connections

For direct profiles use a trusted network, VPN or externally secured endpoint. For built-in SSH see below. **Apple type 30 protects the login exchange only. Desktop traffic and keystrokes are not encrypted by this client.** There is no automatic legacy authentication fallback. Use only machines and accounts you are authorized to control.

`connect`, `status` and MCP `screen_info` return after authentication and desktop initialization. `frame: loading` means the first pixel update is still in flight. `frame: ready` means the initial display extent check has passed, not that the screen is unlocked or a particular application is visible. Observation and input wait for pixels. For end-to-end health checks always request and validate a screenshot too.

For a one-off connection, pipe one password from a secret manager. The example assumes a trusted local helper that prints only the password.

```sh
my-password-helper | macdeskctl connect studio.local:5900 --user alex --password-stdin
macdeskctl studio.local:5900 status
macdeskctl studio.local:5900 screenshot frame.png
macdeskctl disconnect studio.local:5900
```

For repeat use, create `~/.config/macdeskctl/hosts.json` on the controller. Give it mode 600. Replace the examples with real addresses and references. The 1Password provider calls `op-agent item get` for a login with username and password. The Keychain provider is macOS-only. Use `127.0.0.1` for the controlling Mac's own screen. Linux controllers omit the local profile.

```json
{
  "studio": {"address":"studio.local","port":5900,"credential":"op://Agents/Studio Mac"},
  "local": {"address":"127.0.0.1","user":"alex","credential":"keychain:studio-login"}
}
```

A profile's first operation connects automatically. Use explicit target names, or set `MACDESKCTL_HOST=studio` for a shell session. Sessions expire after three idle minutes. A private Unix socket under `~/.cache/macdeskctl/run` connects clients to each on-demand worker. No network listener or permanent service. Access is shared within your OS account. Disconnect before rotating credentials or changing a target address.

```sh
macdeskctl hosts
macdeskctl sessions
macdeskctl studio status
macdeskctl studio screenshot detail.png --region 40 50 500 250
macdeskctl studio find "Details"
macdeskctl studio click-text "Details"
macdeskctl studio wait-text "Settings" --timeout-ms 3000
macdeskctl studio click 360 225 --count 2
macdeskctl studio key cmd+f
printf '%s' 'example' | macdeskctl studio type
macdeskctl studio stream --fps 4 --frames 8 > frames.pngstream
macdeskctl disconnect studio
```

The stream is consecutive PNG images sampled at up to the requested rate. It may repeat an unchanged frame. The default screenshot's long edge is at most 1568 pixels. Use its coordinates for input. Crops and resized images include mapping information. A screenshot file is never overwritten. Use `-` for raw PNG stdout.

`pointer X Y MASK` sets all mouse buttons (1 left, 2 middle, 4 right, 0 release). Use `key-down` and `key-up` for individual transitions. The ordinary click, drag and key commands are preferable for complete gestures. Only vertical scrolling is exposed because some Apple servers treat horizontal scroll as a click. An acknowledged write does not confirm what the app did. Inspect after input, especially after cancellation or an error.

## Text

Apple Vision on Mac reads native pixels. Tesseract on Linux uses a scaled full screen or a native crop. Recognition stays on the controller. `text` returns recognized lines, centers and confidence. `find`, `wait-text` and `wait-gone` use case-insensitive containment. `click-text` requires one exact case-insensitive line, checks confidence and compares the target pixels before clicking. OCR can misread a screen and does not identify control types or authorizations.

## Choose the smallest useful observation

Connect once before short waits. Pick an observation for the question.

| Question | First observation | When to ask for more |
| --- | --- | --- |
| Is a particular label visible? | `find` with a short string | Inspect a crop if it misses or matches more than once |
| Where am I? | `screenshot` with `max_edge=768` | A small crop for fine print, a default screenshot for exact pointing |
| What does a panel say? | `text` with a region | Use a crop for layout, symbols and uncertain OCR |
| Did a dialog change? | `wait_for_change` on the relevant rectangle | Capture that area once it settles |

For text-only clients, use `find` or regional `text` directly. A missed OCR match is inconclusive. Do not infer that an operation worked just because a label stopped being recognized. The same rectangle applies to `text`, `find`, `wait_text` and `wait_gone`. Returned centers are always in the full default screenshot's coordinate space, including when OCR reads a crop. A preview's pixels are not click coordinates. Use the printed mapping and actual dimensions. `click_text` only accepts a whole-screen unique match.

```sh
macdeskctl connect studio
macdeskctl studio screenshot overview.png --max-edge 768
macdeskctl studio text --region 10 0 410 70
macdeskctl studio find Settings --region 10 0 410 70
```

The equivalent MCP arguments for `find` are `{"host":"studio","text":"Settings","region":{"x":10,"y":0,"width":410,"height":70}}`. No server-side guess about model identity is needed. Use a small sequence of stills for visual changes. MCP does not define a standard inline video content block in the [2025-11-25 tools specification](https://modelcontextprotocol.io/specification/2025-11-25/server/tools).

## MCP and API

Register one stdio server with the absolute path to `macdeskctl` and arguments `["mcp"]`. `hosts` lists available targets without opening them. Other tools take `host`. Use [the agent skill](SKILL.md) for routing. Input is never automatically replayed. MCP supplies individual images and change waits. Use the CLI or SDK for continuous frames.

```sh
echo '{"x":100,"y":40}' | macdeskctl studio call move
macdeskctl studio status --json
```

The JSON API returns the MCP content envelope. The [Python SDK](sdk/macdeskctl.py) uses only the standard library and the executable. It shares sessions with MCP and the CLI.

```python
from macdeskctl import Mac  # add sdk/ to PYTHONPATH
mac = Mac("studio")
print(mac.find("Details"))
image = mac.screenshot()
for frame in mac.frames(fps=3, count=5):
    print(len(frame))
mac.disconnect()
```

Rust applications can use [Mac::connect and Mac::call](src/lib.rs) for a separate in-process connection. Resolve credentials via [Profile::resolve or config::credentials](src/config.rs). The calling application owns that connection.

## Checks and provenance

Run `cargo test --locked`, `cargo test --locked --manifest-path vendor/peephole/Cargo.toml`, and `python3 -m unittest discover -s tests`. For live verification, warn about screen sharing first. `python3 tests/live.py studio` checks the CLI and stdio MCP, then disconnects the specified session. It does not send input or save pixels.

The client reuses our fork of [Aaron Roney's Peephole](https://github.com/twitchax/peephole/tree/bf017f61186b1313f569f15078e6d53ff094396e) under its [MIT license](vendor/peephole/LICENSE). Preserve that notice when redistributing. [Review history](REVIEW.md), [prior CLI](bookscreen/README.md) and [legacy T3 launcher](peephole/README.md) describe the earlier deployment. Their installers are for the earlier clients only.

[Verification and known limits](VALIDATION.md) · [Agent routing note](routing.md)

## T3OS

The [desktop extension](t3os/README.md) adds local visual tools on T3OS. Its deployed Linux-only mode keeps private Linux input and shared Mac control on separate MCP servers. Use `desktop` for a T3OS thread's screen, and `macdeskctl` with an explicit target for a Mac.

Text waits include cold login, frame readiness and recognition in their time budget. For a slow Mac, connect first or set a longer timeout (up to 60 seconds). A timed-out wait sends no input. A running Apple Vision request may finish in the background. On Linux, recognition stops when the request is cancelled or reaches the Tesseract limit of 15 seconds. During one wait, identical frames are skipped after a failed match. Subsequent commands start with a fresh observation.

### SSH transport and first observations (0.3)

A saved profile can use an existing OpenSSH alias. For example, keep the direct profile and add a separate route in the same hosts file.

```json
{
  "studio-ssh": {
    "ssh": "studio",
    "address": "127.0.0.1",
    "port": 5900,
    "credential": "op://VAULT_ID/ITEM_ID"
  }
}
```

Use the SSH alias for the destination Mac itself. Configure the SSH username, keys, port and any jump host in OpenSSH. The host key must already be trusted and noninteractive login and TCP forwarding must work. Macdeskctl runs `/usr/bin/ssh -W` with strict host checking and no local listener. Only the remote loopback addresses `127.0.0.1` and `::1` are accepted. The reserved `local` profile cannot use SSH. If forwarding fails the request fails. The Screen Sharing login still comes from the controller's normal credential provider. An SSH profile encrypts traffic to the destination SSH server. Direct profiles retain their previous transport.

For a known target, make the first call a crop. A preceding `connect` or `status` starts the full desktop transfer.

```sh
macdeskctl studio-ssh screenshot detail.png --region 0 0 120 68
macdeskctl studio-ssh screenshot overview.png --max-edge 768
macdeskctl disconnect studio-ssh
```

The CLI, MCP and Python client share the same worker. Cropped screenshots, text, find and visual waits request that area first on a cold saved profile. In Rust use `Mac::from_profile_region` to supply the initial region. The rest of the desktop loads in the background. Regions use default screenshot coordinates, even with a smaller preview. An explicit region must be fully painted. A rectangle crossing empty space between monitors can time out. For an overview the Apple client waits for updates spanning all four edges, since the bounding box may include gaps. This is a heuristic. RFB does not guarantee every interior display has arrived at that point.
