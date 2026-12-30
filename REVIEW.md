# Bookscreen review, 28 December 2026

## Changes verified on the Books

| Finding | Change | Evidence |
| --- | --- | --- |
| The original repo needed an item map missing on all three installed Macs. A reinstall would break credential lookup. | Both clients share one validator. Installers migrate literal references locally before overwriting a launcher. They reject conflicting maps, missing entries and duplicate IDs. | All three migrations succeeded. Tests cover a second run, a conflicting pair of launchers and a fixture that would raise if executed. |
| The original Intel build and arm64 release came through different distribution paths. The repo lacked the MCP server source. | Both builds use the same unmodified upstream v0.1.0 Git tree, locked dependencies and compiler version. | The upstream tree ID is `6e974074a21d81d64eb268064c9690f1f8815092`. 93 upstream tests passed on Corebook. The installed binaries ran on both architectures. |
| Missing configuration broke even tool discovery and CLI help. | Defer configuration reads until a desktop is requested. Check the local installation with `peephole-book doctor`. | All three doctors passed. With a temporary empty home, the real binary listed nine tools before and after the expected configuration error. |
| A tunnel or launcher failure could terminate an agent's MCP process. | Return a tool error, rebuild the discovery process and replay only initialization. Never replay a failed input. | A simulated dropped connection delivered each request once. The next request opened a fresh session. |
| Seed verification ran inside a Python assertion, so optimized Python skipped the operation. | Check the result explicitly. Keep authentication refusals separate from transport outages. | Tests cover denial versus network fallback. The review did not rotate or re-seed credentials. |

## Live checks

Each source Mac ran the installed MCP launcher for all three targets. All nine sessions listed nine tools, returned a PNG, and reported the expected desktop, Apple login type 30 and enabled input. The default PNG sizes were 1568 × 1014 for Forgebook, 1568 × 1018 for Corebook and 1568 × 980 for Relaybook. The separate Bookscreen CLI read native frames from all three.

These checks used the MCP stdio interface directly. They did not exercise a fresh T3 conversation, send input or change permissions. Corebook previously showed inconsistent input while a Dock overlay was present. Confirm focus visually before sending input and check the result afterward.

## Limits and maintenance

- The shared desktop has no exclusive controller. A local user or another agent can change focus. A tool acknowledgement alone cannot confirm which app received input.
- A fresh build needs Xcode tools, a network connection for the Rust toolchain and Cargo dependencies, and all three Macs for the fleet installer. The repository includes the Peephole source and lockfile. It does not mirror the Rust registry.
- The existing Screen Sharing Keychain cache can outlive a vault change. Follow the [cache maintenance instructions](peephole/README.md#local-credentials) after password rotation. The review left service-account provisioning unchanged.
- Peephole warns about the mode of the inherited anonymous pipe on macOS. The launcher passes the login by file descriptor without writing a named password file.
- The CLI links against Homebrew LibVNCClient and libpng. These external packages are separate from the MIT-licensed Peephole source tree.

## Council follow-up, 30 December 2026

The upstream snapshot described above is the original baseline. The local fork now acknowledges socket writes, rejects stale gesture events and tests a dropped connection during typing. The bridge separates request intake from ordered delivery so cancellation and ping remain responsive. A write acknowledgement cannot confirm a GUI change. The network may deliver only part of an interrupted gesture.

Setup now checks the cache recipe and artifact digests, records installed file hashes, and points agents from host facts to the target desktop skill. Use the separate environment-registration comparison and fresh-session routing cases described in [Fleet verification](peephole/README.md#fleet-verification).
