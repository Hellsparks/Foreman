import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";

// https://vite.dev/config/
export default defineConfig(({ mode }) => {
  // FOREMAN_DEV_LAN=1 (environment or frontend/.env.local): listen on all
  // interfaces so phones on wifi/Tailscale can reach the dev UI. Off by default:
  // the dev server then stays on localhost.
  const lan = loadEnv(mode, ".", "FOREMAN_").FOREMAN_DEV_LAN === "1";
  return {
    plugins: [react()],
    server: {
      ...(lan
        ? {
            host: true,
            // IPs are always allowed; also allow Tailscale MagicDNS names.
            allowedHosts: [".ts.net"],
          }
        : {}),
      // Dev: proxy API and WebSocket to the Rust server on port 9090.
      // In production the same server serves both the frontend and the API.
      proxy: {
        "/api": "http://localhost:9090",
        "/theme": "http://localhost:9090",
        "/ws": {
          target: "ws://localhost:9090",
          ws: true,
        },
      },
    },
  };
});
