# A Desktop panel for T3 Code

Design against T3 Code `efbc915e3c2`. This is a proposal. The current installation uses external MCP servers.

## First slice

Follow the Device panel pattern. Give a thread a Desktop tab with an explicit target picker. Show the environment, machine, private or shared status and transport before opening. Opening requests a preview. The user can refresh, zoom to a region or close the view. Use snapshots initially. Avoid running a video pipeline or continuously polling an idle Mac. A shared Mac always shows its identity alongside the image.

- Define a discriminated target in `packages/contracts/src/desktop.ts`. Use a private T3OS space on a linked environment or a shared Mac profile on a controller. The client receives opaque IDs and capabilities. Keep credentials, SSH arguments and arbitrary paths out of the contract.
- Implement a thread-scoped DesktopService in `apps/server/src/desktop/`. Resolve the thread and environment from the authenticated invocation. Bind each handle to its owner and target. Drop pending calls on cancellation. Closing a view must leave other callers' workers intact.
- Register `desktop_list`, `desktop_open`, `desktop_observe`, `desktop_act` and `desktop_close` through `apps/server/src/mcp/toolkits/desktop/` and `McpHttpServer.ts`. Follow the Device toolkit's separate image registration and external-client visibility gates. Return supported actions on open, then validate them on the server. Keep observations separate from input permissions. Check AgentContextBudget before enabling discovery.
- Add `apps/web/src/components/desktop/DesktopPanel.tsx` via `components/chat/RightPanelSurfaceContent.tsx`. Reuse the existing right panel surface and loading, offline and reconnect states. Keep images in memory and out of telemetry. Show the crop origin and scale. Discard stale image responses after target switches.

## Backend adapters

On Linux, bind one persistent T3OS desktop MCP process to the owning thread on its environment. Reuse the existing private DISPLAY and spectator link. Advertise windows, launch and open_url only on that backend. On a Mac profile call the existing macdeskctl MCP server on the selected controller. SSH is an optional profile transport. Do not use it to run desktop commands. Keep Mac input subject to independent shared-console authorization. Never inherit private Linux automatic approvals or silently switch targets. Avoid advertising duplicate external and native tools when opting in.

Start with read-only previews behind a feature flag. Test cross-thread isolation, disconnected hosts, crop coordinate mapping, cancellation, disabled capabilities, shared input rejection, and closing one of two views. Add input only after those tests pass. A live spectator stream can follow if snapshot latency warrants it.
