# Tessera desktop

The Tessera interface: a Vite, React and TypeScript front end over the
`tessera-server` HTTP API and event stream. The daemon serves the built
interface itself, and `src-tauri/` holds a Tauri 2 shell for a native window.

## Development

```sh
# 1. Start the daemon (from the workspace root)
cargo run -p tessera-server -- ./tessera.db 127.0.0.1:4321

# 2. Start the dev server (from apps/desktop)
npm install
npm run dev            # http://localhost:5173

# Type check and production build
npm run build          # writes dist/
```

API requests go to the origin the interface was loaded from. The dev server
proxies `/api` and `/mcp` to the daemon on `127.0.0.1:4321`. To point a
separately hosted interface at a daemon elsewhere, set `VITE_TESSERA_API`.

The API requires a login. The daemon prints the sign-in address at startup:
open `/login#<code>` with the one-time code from `login.code` beside the
database, or paste the token from `api.token` on the sign-in screen.

To import photos, enter a folder path in the top bar and press **Watch**. The
grid updates as files are imported, and the folder stays watched for new
files.

## Native app (Tauri)

The Tauri shell is in `src-tauri/`. It needs the Tauri CLI and the system
webview libraries (on Debian and Ubuntu: `libwebkit2gtk-4.1-dev`,
`libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`):

```sh
npm install -D @tauri-apps/cli@^2
npx tauri icon path/to/icon.png    # generate src-tauri/icons/*
npx tauri dev                      # run in a native window
npx tauri build                    # build a distributable bundle
```

`tauri dev` runs `npm run dev` and loads it in a native window, and
`tauri build` runs `npm run build` and packages `dist/`. The daemon still
runs as a separate process; bundling it as a Tauri sidecar is not done yet.
