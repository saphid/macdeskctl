# Bookscreen

One macOS or Linux executable for operating a Mac with built-in Screen Sharing. The target needs a reachable Screen Sharing endpoint and an authorized Mac account. No target helper, SSH server, Accessibility grant, legacy VNC password or agent runtime is required.

## Start here

Build with Rust 1.93+ and a system linker. macOS builds also use the Xcode command line tools. Linux OCR needs the optional `tesseract-ocr` package. All other Linux commands work without OCR.

```sh
cargo build --release --locked
./install
bookscreen --help
```

Use a trusted network, VPN or externally secured endpoint. **Apple type 30 protects the login exchange only. Desktop traffic and keystrokes are not encrypted by this client.** There is no automatic legacy authentication fallback. Use only machines and accounts you are authorized to control.

For a one-off connection, pipe one password from a secret manager. The example assumes a trusted local helper that prints only the password.

```sh
my-password-helper | bookscreen connect studio.local:5900 --user alex --password-stdin
bookscreen studio.local:5900 status
bookscreen studio.local:5900 screenshot frame.png
bookscreen disconnect studio.local:5900
```

For repeat use, create `~/.config/bookscreen/hosts.json` on the controller. Give it mode 600. Replace the examples with real addresses and references. The 1Password provider calls `op-agent item get` for a login with username and password. The Keychain provider is macOS-only. Use `127.0.0.1` for the controlling Mac's own screen. Linux controllers omit the local profile.

```json
{
  "studio": {"address":"studio.local","port":5900,"credential":"op://Agents/Studio Mac"},
  "local": {"address":"127.0.0.1","user":"alex","credential":"keychain:studio-login"}
}
```

A profile's first operation connects automatically. Use explicit target names, or set `BOOKSCREEN_HOST=studio` for a shell session. Sessions expire after three idle minutes. A private Unix socket under `~/.cache/bookscreen/run` connects clients to each on-demand worker. No network listener or permanent service. Access is shared within your OS account. Disconnect before rotating credentials or changing a target address.

```sh
bookscreen hosts
bookscreen sessions
bookscreen studio status
bookscreen studio screenshot detail.png --region 40 50 500 250
bookscreen studio find "Details"
bookscreen studio click-text "Details"
bookscreen studio wait-text "Settings" --timeout-ms 3000
bookscreen studio click 360 225 --count 2
bookscreen studio key cmd+f
printf '%s' 'example' | bookscreen studio type
bookscreen studio stream --fps 4 --frames 8 > frames.pngstream
bookscreen disconnect studio
```

The stream is consecutive PNG images sampled at up to the requested rate. It may repeat an unchanged frame. The default screenshot's long edge is at most 1568 pixels. Use its coordinates for input. Crops and resized images include mapping information. A screenshot file is never overwritten. Use `-` for raw PNG stdout.

`pointer X Y MASK` sets all mouse buttons (1 left, 2 middle, 4 right, 0 release). Use `key-down` and `key-up` for individual transitions. The ordinary click, drag and key commands are preferable for complete gestures. Only vertical scrolling is exposed because some Apple servers treat horizontal scroll as a click. An acknowledged write does not confirm what the app did. Inspect after input, especially after cancellation or an error.

## Text

Apple Vision on Mac and Tesseract on Linux read the default screenshot locally. `text` returns recognized lines, centers and confidence. `find`, `wait-text` and `wait-gone` use case-insensitive containment. `click-text` requires one exact case-insensitive line, checks confidence and compares the target pixels before clicking. OCR can misread a screen and does not identify control types or authorizations.

## MCP and API

Register one stdio server with the absolute path to `bookscreen` and arguments `["mcp"]`. `hosts` lists available targets without opening them. Other tools take `host`. Use [the agent skill](SKILL.md) for routing. Input is never automatically replayed. MCP supplies individual images and change waits. Use the CLI or SDK for continuous frames.

```sh
echo '{"x":100,"y":40}' | bookscreen studio call move
bookscreen studio status --json
```

The JSON API returns the MCP content envelope. The [Python SDK](sdk/bookscreen.py) uses only the standard library and the executable. It shares sessions with MCP and the CLI.

```python
from bookscreen import Mac  # add sdk/ to PYTHONPATH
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
