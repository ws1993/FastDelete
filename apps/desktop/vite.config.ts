import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const pkg = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf-8")) as {
  version: string;
};

// Tauri 期望固定端口，且不要在 Rust 编译时被 vite 清屏
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  define: {
    // 版本号唯一来源：package.json（与 Cargo.toml / tauri.conf.json 由 bump_version.py 同步）
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "chrome110",
    outDir: "dist",
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
