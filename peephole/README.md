# Peephole on the Books

Agents on each Mac can select any of the three shared desktops. See [the installed skill](SKILL.md) for usage and consent rules.

Every Mac runs its own Peephole 0.1.0 executable. Both architectures are built on Corebook from the pinned upstream tree in this repo. The launcher uses loopback for its own desktop and SSH directly to the target for a remote desktop. No other Book needs to be online.

Local Forgebook sessions use Forgebook's op-agent. Corebook and Relaybook call their local op-agent. It tries the fleet service account in the login Keychain first, then uses lxso1 if the entry is absent or inaccessible. They can fall back to their local Keychains on network outages. A vault refusal fails the request. Forgebook SSH sessions also use lxso1. The service account token stays on its original host. An anonymous pipe supplies the selected Mac login to Peephole. The release may warn about /dev/fd file mode because macOS reports anonymous pipes as 0660. There is no named password file.

The native peephole-book launcher handles standard MCP initialization, tools/list and ping in one process. Each installation generates discovery.json by querying its own release with an empty environment. A missing or changed snapshot, richer capability negotiation or an unsupported request falls through to the Python launcher and the real server. Only tools/call opens the authenticated instance. A private pipe transfers up to 12 KiB of initialization and buffered input before the launcher replaces itself with Python. Python finishes partial frames from stdin, replays only initialization and serializes requests for that client. See the [measurements and offline checks](benchmark.md) for the first-call tradeoff. Remote targets use a temporary loopback port forwarded through host-key-checked SSH. No launch agent, permanent listener or T3 secret is installed. A failed transport returns a tool error. The next request can reconnect without repeating the failed action. Check the actual desktop before repeating input.

## Reinstall from Forgebook

1. Run `./install` on Forgebook to deploy all three hosts. The installer validates all three local configurations first. Corebook runs upstream tests and compiles both architectures on a cache miss. Its cache key covers the build script, pinned runtime tree and locked native launcher source. All four runtime and launcher artifact digests are checked before reuse and again after transfer. The isolated toolchain is removed after compilation. Neither deployment host is a runtime intermediary.
2. Keep the existing T3 registrations. For a fresh environment set up one enabled non-eager MCP server per target with T3's `t3_mcp_server_update`. Use `peephole_TARGET` as its name, the absolute path of the source user's ~/.local/bin/peephole-book as command and TARGET as the only argument. No environment variables are required.
3. Warn the user about sharing indicators. Run `python3 verify.py` on each source Mac to test discovery, screenshots, target names, Apple login and advertised input. To test just the routes independent of Forgebook, run `python3 verify.py corebook relaybook` on Corebook and Relaybook. No mouse or keyboard events are sent.

Existing sessions may cache their tool lists. Start a fresh agent session for the new skill and servers. To disable access remove the three registrations through T3's MCP update tool on each environment.

## Local credentials

From a logged-in Corebook or Relaybook desktop, run the installed ~/.local/share/peephole/seed once with lxso1 reachable. It fills missing entries only. The Keychain service is `peephole-screen-sharing-v1`, with the 1Password item ID as account. Each entry is a login pair, never the fleet token. Run `PEEPHOLE_LOCAL_ONLY=1 /usr/bin/python3 ~/.local/share/peephole/verify.py` to test without fallback.

Cached logins persist independently of 1Password access. After an authorized password rotation, remove only that target's obsolete entry in Keychain Access on each caching Mac and rerun seed. Do not repeatedly retry a failed login. Revoking the service account alone does not invalidate cached Mac passwords.


## Fleet verification

The installer adds one route to the host facts on each Book. It installs a digest manifest for the launcher, generated discovery snapshot, skill, binary and runtime helpers. Run `peephole-book doctor` on each Mac to detect local drift. This check cannot see the agent session.

Use T3's `t3_environment_links` and `t3_mcp_servers_read` on each environment. Pipe a JSON object keyed by source host to `python3 peephole/fleet.py`. Each value contains the source user's independently verified `home` and the returned `servers` map restricted to Peephole's enabled flag, command and args. Do not include env, tokens or headers. Check project overrides separately. A fresh session must also expose the target tools.

Requests run in order. Ping stays responsive during long calls. Cancelling a queued request suppresses it. Cancelling an active gesture ends its child process and cannot undo events already sent. A child response timeout ends the session. Inspect the intended target before further input.

For a routing evaluation, give a fresh agent only the prompts from [the test cases](../tests/routing.json), one at a time, and the installed skill catalog. Ask for the intended first tool, target and conditions for input without connecting. Grade the answers against the remaining fields. This checks intent separately from the live desktop smoke test.
