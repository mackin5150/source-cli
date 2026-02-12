# src-cli (MVP)

`src-cli` loads `.env` files by profile and runs commands with the resolved environment.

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
src run dev -- npm start```
