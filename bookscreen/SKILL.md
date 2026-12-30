---
name: bookscreen
description: Use on Forgebook for explicit Bookscreen CLI requests or one-shot desktop status and capture. For multi-step remote Mac GUI work use the peephole skill.
---

Use `~/.local/bin/bookscreen HOST` on Forgebook. Hosts are `forgebook`, `relaybook`, and `corebook`. Each command reconnects to the live shared desktop and authenticates with op-agent. No password entry is needed for the connection.

Warn Alex before focus changes or input. Inspect a current frame before acting, confirm the intended app and field, and check the result after each action. Stop for human consent, protected system permissions, or authentication prompts. Do not use remote input to get around a blocked approval. Never send messages or make purchases.

```sh
d=$(mktemp -d)
bookscreen relaybook shot "$d/before.png"
# View the PNG locally. Coordinates are pixels from the top left at original size.
bookscreen relaybook status
```

Use a fresh path per shot. Remove your captures when done. Inspect the desktop again after any failure before retrying input. Never commit frames. Use `status` to check login and frame size without writing a file.
