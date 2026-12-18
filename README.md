# Baleen

Baleen shows where your Mac's disk space, memory, and CPU go, grouped by app and project, and suggests what to clean up.

- Storage, memory, and CPU broken down by app, project, workspace, package manager, and data purpose
- Optimization plan for regenerable data that has gone unused (caches, logs, build output)
- Detection of growing caches, orphaned app data, unused apps, idle memory, and background CPU
- Cleanup moves items to the Trash and can be undone from the history
- Alert rules for disk, memory pressure, and CPU
- `baleen` CLI that outputs JSON for scripts and AI agents

Everything runs locally. Baleen never deletes files automatically and sends nothing to external servers.

## Requirements

macOS 14 or later.

## Install

Download the latest release from [Releases](https://github.com/daigo38/Baleen/releases/latest).

## Build from source

Requires Rust and Bun.

```sh
bun install
scripts/package.sh --install   # installs /Applications/Baleen.app and ~/.local/bin/baleen
```

For development:

```sh
bun run dev
```

## CLI

```sh
baleen scan --text
baleen report --text
baleen report --plan memory --text
baleen live --group-by workspace,role --all
```

Run `baleen --help` for all options.

## License

[MIT](LICENSE)
