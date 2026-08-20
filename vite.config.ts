import { defineConfig } from "vite";

// Tauri sert le front depuis ce dev server puis depuis dist/ en production.
export default defineConfig({
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: "safari15", emptyOutDir: true },
});
