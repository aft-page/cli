# aft CLI

The open-source command line for [aft.page](https://aft.page): deploy a folder, get a
live URL. One native binary, no Node.js required. MIT licensed.

```bash
curl -fsSL https://aft.page/install | sh
aft deploy
```

This repo is the client only. It talks to the hosted API at `https://api.aft.page`.

**No login:** `aft deploy` (and `aft init`). `aft deploy --check` prints preflight JSON and does not upload.  
**Login required:** everything else — same as the project dashboard after claim.

## Build

```bash
cargo build --release      # target/release/aft
cargo test                 # unit + binary-level checks
```

## Commands

| Command | Login? | Behavior |
| --- | --- | --- |
| `aft deploy [dir]` | no | Detect framework; offer/run build if needed; upload `dist/` / `out/` / `build/`. Human mode: URL on stdout, Personal offer on stderr. `--json` is the JSON result only (no offer). |
| `aft deploy --check` | no | Preflight JSON (local rules + API inference). Exit 2 if blocked |
| `aft init` | no | Detect + confirm framework; write `aft.json` |
| `aft update` | no | Reinstall latest CLI; first run asks about anonymous analytics |
| `aft login` | — | Browser sign-in (loopback); claims `.aft/state.json` if present |
| `aft logout` / `aft whoami` | yes | Session |
| `aft sites` | yes | List claimed projects |
| `aft open` | yes | Open live URL |
| `aft rename <slug>` | yes | Change the site URL |
| `aft domains` / `aft domain add\|refresh\|remove\|request-access` | yes | Custom domains |
| `aft env list\|set\|unset` | yes | Secrets vault |
| `aft migrate vercel` | yes | Copy Vercel env → aft secrets |
| `aft visibility public\|private` | yes | Access |
| `aft invite <email> [view\|edit\|admin]` / `list` / `revoke` | yes | Email invites; view is free, edit/admin are Team |
| `aft logs [n]` | yes | Recent requests, app console output, rejected deploys |
| `aft rollback [v<N>]` / `aft promote v<N>` | yes | Version history / make a held preview live |
| `aft clone [slug] [dir]` | yes | Clone a site's versions with git, one commit each |
| `aft plugins add` | — | Agent Plugin installer |

## Distribution

`install.sh` downloads the prebuilt binary for the host (`aft-<os>-<arch>`) from
`$AFT_CLI_BASE` (default `https://aft.page/cli`): `darwin-arm64`, `darwin-x64`,
`linux-x64`, `linux-arm64`.

## Release

```bash
sh build-all.sh      # dist/aft-darwin-arm64, -darwin-x64, -linux-x64, -linux-arm64
```

Pushing a `v*` tag runs `.github/workflows/release.yml`, which builds all four
binaries and attaches them to a GitHub Release. `build-all.sh` strips local
paths from the binaries (`--remap-path-prefix`), so they are reproducible
across machines.

## Contributing

Issues and pull requests are welcome. Run `cargo test` and `cargo clippy` first.
Bugs that need account access: email the address on [aft.page](https://aft.page).

## License

[MIT](./LICENSE)
