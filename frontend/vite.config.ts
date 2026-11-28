import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri 开发时前端跑在 5173，固定端口免得 devUrl 对不上
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    outDir: "dist",
    target: "esnext",
    sourcemap: false,
  },
});
