/// <reference types="vitest" />

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: {
    // Bind to all interfaces so the dev server is reachable from other
    // devices on the network (e.g. over Tailscale). `host: true` resolves to
    // 0.0.0.0.
    host: true,
    port: Number(process.env.PORT) || 5173,
    // Allow requests from arbitrary hostnames while developing on a LAN or
    // Tailscale. Use a more restrictive value in production if needed.
    // Vite accepts `allowedHosts: "all"` to permit any host.
    allowedHosts: ['ankit'],
    proxy: {
      "/api": {
        target: process.env.BACKEND_URL || "http://127.0.0.1:3000",
        changeOrigin: true
      }
    }
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: "./src/test/setup.ts"
  }
});
