import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// A relative base keeps asset URLs valid when the built app is loaded from the
// Tauri file protocol.
export default defineConfig({
  plugins: [react()],
  base: './',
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
  build: { outDir: 'dist', emptyOutDir: true },
});
