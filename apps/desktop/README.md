# Tessera Desktop

The Tessera GUI — a Vite + React + TypeScript front-end over the `tessera-server`
daemon's HTTP API + SSE event stream, wrapped as a desktop app by Tauri 2.

## Run it (web, against a running daemon)

```sh
# 1. Start the daemon (from the workspace root)
cargo run -p tessera-server -- ./tessera.db 127.0.0.1:4321

# 2. Start the front-end (from apps/desktop)
npm install
npm run dev            # http://localhost:5173

# type-check + production bundle
npm run build          # -> dist/
```

The API base defaults to `http://127.0.0.1:4321`; override with
`VITE_TESSERA_API` if the daemon listens elsewhere.

Enter a folder path in the top bar and click **Scan** — the grid fills as photos
import, driven live by the SSE stream. Search, open albums, and click a photo for
its EXIF/location detail.

## Build the native desktop app (Tauri)

The Tauri shell lives in `src-tauri/`. It needs the Tauri CLI and system webview
libraries (on Debian/Ubuntu: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`,
`libayatana-appindicator3-dev`, `librsvg2-dev`):

```sh
npm install -D @tauri-apps/cli@^2
npx tauri icon path/to/icon.png    # generate src-tauri/icons/*
npx tauri dev                      # run the desktop window
npx tauri build                    # produce a distributable bundle
```

`tauri dev` runs `npm run dev` and loads it in a native window; `tauri build`
runs `npm run build` and packages `dist/`. The daemon runs as a separate process
for now (bundling it as a Tauri sidecar is a later step).
