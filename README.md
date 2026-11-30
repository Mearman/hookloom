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
pnpm test:e2e
```

`pnpm test:e2e` installs the built package into Claude Code and Codex in throwaway home directories, so it needs a build first, and npm 11.10 or later for its release-age cases.

## Licence

MIT
