# Bookscreen

Control the shared desktop of Forgebook, Corebook or Relaybook through Apple Screen Sharing. The repository contains two clients.

- [Peephole integration](peephole/README.md) gives T3 agents a persistent desktop connection, screenshots and input tools. Each Mac runs [Peephole](https://github.com/twitchax/peephole) locally. The installer builds both Mac architectures from the [vendored source](vendor/peephole).
- [Bookscreen CLI](bookscreen/README.md) runs individual commands on Forgebook using LibVNCClient. [The comparison](bookscreen/alternatives.md) records the initial evaluation before the Peephole deployment.

## Setup

Enable Screen Sharing on the intended Macs and configure the named SSH aliases with verified host keys. Install the fleet credential helper on Forgebook. The existing fleet service account must be able to read the appropriate login items in the Agents vault.

The installer migrates item IDs from older Bookscreen and Peephole launchers locally without running their code. On a fresh host, create a private `~/.config/bookscreen/items.json` mapping the three host names to 1Password item IDs. The file contains references only. Replace the placeholders with 26-character item IDs and set file mode 600.

```json
{
  "forgebook": "<forgebook item ID>",
  "corebook": "<corebook item ID>",
  "relaybook": "<relaybook item ID>"
}
```

Follow the installation instructions for your chosen client. Check the [Peephole agent instructions](peephole/SKILL.md) before using a shared desktop. Live tests may show a sharing indicator. Input affects the person using the Mac.

## Local checks

Run `python3 -m unittest discover -s tests` without credentials or a desktop connection. Build the CLI on macOS with `bookscreen/build`. Keep credentials, local config, screenshots and compiled clients out of Git.


## Ownership and provenance

Bookscreen, the launcher, deployment scripts and integration tests are maintained here. [Peephole v0.1.0](https://github.com/twitchax/peephole/tree/bf017f61186b1313f569f15078e6d53ff094396e) is Aaron Roney's work, distributed under the [MIT license](vendor/peephole/LICENSE). Commit 178aa1e preserves the unmodified upstream snapshot. Our local changes bind each gesture to one connection and wait for the socket writer before reporting input. They also [release desktop and decoder memory on idle disconnect](benchmarks/idle.md). Preserve these changes when updating upstream. The source tree ID is checked by `peephole/compile`. Updating it requires reviewing the new upstream revision, replacing the snapshot, and updating the expected tree and version checks together.

The [review](REVIEW.md) describes the fixes and remaining limitations. For a local installation check run `~/.local/bin/peephole-book doctor`.
