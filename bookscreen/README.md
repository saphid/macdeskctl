# Bookscreen

A Forgebook CLI for controlling the current desktop via macOS Screen Sharing.
It runs one command per connection. No listener, launch agent, clipboard or
saved password is required. LibVNCClient negotiates Apple Remote Desktop
authentication. Remote connections use a host-key-checked SSH stream to the
Mac's loopback port 5900. Forgebook uses its own loopback port.

On Forgebook, with Homebrew, Xcode command line tools, op-agent and working
SSH aliases for corebook and relaybook, run `brew install libvncserver libpng`
and `./install`. This builds the client, installs it under ~/.local/share/bookscreen,
links ~/.local/bin/bookscreen and installs the local agent skill. Re-run after
source changes. The Agents vault item identifiers are in ~/.config/bookscreen/items.json.
Override with BOOKSCREEN_COREBOOK_ITEM and BOOKSCREEN_COREBOOK_VAULT
(or the other uppercase host names). Use item identifiers only.

See [the agent instructions](SKILL.md) for the screenshot and input loop.
Commands emit JSON including physical pixel dimensions. Success for input
means the server processed a subsequent frame request. Verify the effect in
a new screenshot. The pointer and keyboard are shared with the user.
Text assumes a US-style layout, printable ASCII and a maximum of 512 characters.
Use `bookscreen corebook key --help` for named keys. Each action reads the
vault, so avoid polling. Captures contain private desktop data.

For a live test with permission to take focus, run `swift InputTest.swift`
on the target Mac. Check the green window is visible in a fresh screenshot,
click its center, then send `printf '%s' 'Abc123!' | bookscreen HOST type`.
The test prints click and matched on success and exits automatically.
