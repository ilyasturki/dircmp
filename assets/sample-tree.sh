#!/usr/bin/env bash
# Usage: sample-tree.sh <dir>
# Builds the left/ and right/ folders that pairing.tape and hunks.tape record.
set -eu
left=$1/left right=$1/right
for folder in "$left" "$right"; do
    if [ -e "$folder" ] || [ -L "$folder" ]; then
        echo "$0: $folder is already there, nothing written" >&2
        exit 1
    fi
done
mkdir -p "$left/docs" "$left/src" "$left/services"

printf '# shop\n\nThe storefront API.\n' >"$left/README.md"
printf '{\n  "name": "shop",\n  "private": true\n}\n' >"$left/package.json"
printf '# Setup\n\nRun `npm start`.\n' >"$left/docs/setup.md"
printf 'export * from "./server"\n' >"$left/src/index.ts"
for name in auth billing cache email queue search; do
    printf 'export function %s() {\n  return connect("%s")\n}\n' "$name" "$name" >"$left/services/$name.ts"
done
cat >"$left/src/server.ts" <<'TS'
import { createApp } from "./app"

const host = "localhost"
const app = createApp()
const port = 3000

app.use(logger())
app.use(cors({ origin: "*" }))
app.use(json())

app.get("/health", health)

app.listen(port, host)
TS

cp -R "$left" "$right"
mv "$right/services" "$right/providers"
printf 'export function auth() {\n  return connect("auth", { retry: 3 })\n}\n' >"$right/providers/auth.ts"
printf 'export function email() {\n  return connect("smtp")\n}\n' >"$right/providers/email.ts"
cat >"$right/src/server.ts" <<'TS'
import { createApp } from "./app"

const host = "localhost"
const app = createApp()
const port = 8080

app.use(requestId())
app.use(cors({ origin: "shop.dev" }))
app.use(compress())

app.get("/health", health)

app.listen(port, host)
TS

# Same dates everywhere, so only contents differ.
find "$left" "$right" -exec touch -d '2026-01-15 10:00:00' {} +
