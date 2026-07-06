import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// A relative base keeps asset URLs valid when the built app is loaded from the
// Tauri file protocol.
export default defineConfig({
  plugins: [react()],
  base: './',
  server: { port: 5173, strictPort: true },
  build: { outDir: 'dist', emptyOutDir: true },
});
