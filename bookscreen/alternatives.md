# Screen Sharing alternatives, 28 December 2026

**Recommendation** — Keep the Bookscreen command and 1Password integration. Try replacing the C helper with [vncdotool 2.0.0](https://pypi.org/project/vncdotool/2.0.0/) behind that interface. For a dedicated MCP server, evaluate [Peephole](https://github.com/twitchax/peephole) first.

## What ran on the Books

The released vncdotool Python package ran in an isolated Python 3.12 environment on Forgebook. The test used Bookscreen's credential reader in memory, loopback for Forgebook and host-key-checked SSH over private Unix sockets for the other two. Each session captured and decoded two PNGs in memory without reconnecting.

| Host | Frame size in pixels | Input test with vncdotool |
| --- | --- | --- |
| Forgebook | 3456 × 2234 | Not run |
| Relaybook | 2880 × 1800 | The AppKit test window reported click and matched the exact text `Abc123!` |
| Corebook | 3024 × 1964 | Not run. The earlier Bookscreen focus problem remains unresolved |

For replication, use [api.connect](https://github.com/sibson/vncdotool/blob/a0b3ac5ad/vncdotool/api.py) with the macOS username and password, a shared VNCDoToolFactory with force_caps enabled, and a fresh private socket path per SSH session. A reused socket path failed with ConnectionRefusedError after the first tunnel closed. Inspect the green test window before clicking its center, then wait for its click event before sending characters with keyPress. No protected prompt was tested.

The API can reuse a connection across actions. Bookscreen currently reauthenticates for each action. Simply replacing the helper while retaining one process per action would preserve that overhead. Before switching, test input on both remaining Macs, verify focus after reconnects, and preserve SSH host verification and the current restriction to Apple login. The Python package adds Twisted and Pillow dependencies.

## Other candidates reviewed without live credentials

- [Peephole](https://github.com/twitchax/peephole/tree/816a5f6d0) implements Apple type 30, with a mock Mac test. It offers persistent stdio MCP sessions, fresh screenshots after input, drag, scroll and key combinations. One target per server. Keep SSH for transport and use a scoped credential launcher. Check its authentication fallback policy before adoption.
- [Claude KVM](https://github.com/ARAS-Workspace/claude-kvm) documents named targets, local Vision OCR and arbitration between controllers. Its default setup adds a daemon and stores passwords in Keychain. That duplicates the fleet's credential storage.
- [AI Remote Computer](https://github.com/hongkongkiwi-ai-lab/ai-remote-computer/tree/d8225f112) implements Apple login types 30, 33 and 36, SSH tunneling and session controls. A broader gateway than needed for three Macs.
- [regulad/vnc-mcp](https://github.com/regulad/vnc-mcp) explicitly excludes Apple Remote Desktop authentication.
- Apple's installed Screen Sharing app exposes only GetURL in its Screen Sharing AppleScript suite. The existing fleet-vnc script opens a viewer. Neither provides the screenshot and input API sought here.

These findings concern ordinary shared desktop input. They do not establish whether the reported Allow or Accept failures come from CUA, macOS or the application.
