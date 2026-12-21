import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const xtermHash = createHash("sha256")
  .update(
    readFileSync(new URL("./node_modules/@xterm/xterm/lib/xterm.js", import.meta.url)),
  )
  .digest("hex")
  .slice(0, 16);

export default defineConfig({
  plugins: [react()],
  cacheDir: `node_modules/.vite/xterm-${xtermHash}`,
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "es2022",
    rollupOptions: {
      output: {
        manualChunks: {
          terminal: [
            "@xterm/xterm",
            "@xterm/addon-fit",
            "@xterm/addon-search",
            "@xterm/addon-web-links",
          ],
        },
      },
    },
  },
});
