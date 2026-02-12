# source-cli (MVP)

`source-cli` loads `.env` files by profile and runs commands with the resolved environment.

## Resolution order (later overrides earlier)

For profile `<profile>`:

1. `.env`
2. `.env.<profile>`
3. `.env.local`
4. `.env.<profile>.local`
5. CLI overrides: `--set KEY=VALUE`

Missing files are allowed (use `validate --strict` to enforce).

## Examples

Run a command with `dev` profile:
```bash
source run dev -- npm start```
