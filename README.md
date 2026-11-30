# hookloom

One hook registry for Claude Code and Codex.

Both harnesses install hookloom as a plugin. It registers a single dispatcher on their lifecycle events, and the dispatcher runs whatever your registry lists for the event, so a hook is written once and applies to both.

## Development

```sh
pnpm install
pnpm typecheck
pnpm lint:check
pnpm test
pnpm build
```

## Licence

MIT
