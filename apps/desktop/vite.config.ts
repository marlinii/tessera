import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// Absolute asset URLs, because the app has real routes: loaded from
// /asset/12, a relative base would look for the bundle at /asset/static/…
// and find nothing. Tauri v2 serves the frontend from its own origin root, so
// absolute paths are correct there too.
export default defineConfig({
  plugins: [react()],
  base: '/',
  server: {
    port: 5173,
    strictPort: true,
    // In development the app is served by vite and the daemon runs beside it,
    // so the API paths are forwarded. In production the daemon serves both and
    // no proxy exists — which is why the client uses same-origin URLs.
    proxy: {
      '/api': { target: 'http://127.0.0.1:4321', changeOrigin: false, ws: false },
      '/mcp': { target: 'http://127.0.0.1:4321', changeOrigin: false },
    },
  },
  // Build output lives under /static so it can never shadow an app route —
  // /assets is a view in this app.
  build: { outDir: 'dist', emptyOutDir: true, assetsDir: 'static' },
});
