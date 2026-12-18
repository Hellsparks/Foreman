import { readFileSync } from "node:fs";
import { defineConfig, loadEnv, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

/** Writes dist/sw.js: src/pwa/sw.js with this build's id and shell files. */
function serviceWorker(buildId: string): Plugin {
  return {
    name: "foreman-service-worker",
    apply: "build",
    generateBundle(_options, bundle) {
      const shell = [
        "/index.html",
        "/manifest.webmanifest",
        "/icons/icon.svg",
        "/icons/icon-192.png",
        // Scripts and styles; fonts are cached as the page asks for them.
        ...Object.keys(bundle)
          .filter((f) => /\.(js|css)$/.test(f))
          .map((f) => `/${f}`),
      ];
      const source = readFileSync(new URL("./src/pwa/sw.js", import.meta.url), "utf8")
        .replace("__BUILD_ID__", buildId)
        .replace("= __SHELL__;", `= ${JSON.stringify(shell)};`);
      this.emitFile({ type: "asset", fileName: "sw.js", source });
    },
  };
}

// https://vite.dev/config/
export default defineConfig(({ mode }) => {
  const buildId = Date.now().toString(36);
  // FOREMAN_DEV_LAN=1 (environment or frontend/.env.local): listen on all
  // interfaces so phones on wifi/Tailscale can reach the dev UI. Off by default:
  // the dev server then stays on localhost.
  const lan = loadEnv(mode, ".", "FOREMAN_").FOREMAN_DEV_LAN === "1";
  return {
    plugins: [react(), serviceWorker(buildId)],
    define: { __BUILD_ID__: JSON.stringify(buildId) },
    server: {
      ...(lan
        ? {
            host: true,
            // IPs are always allowed; also allow Tailscale MagicDNS names.
            allowedHosts: [".ts.net"],
          }
        : {}),
      // gcode-gpu is a git submodule in ../libs, linked into node_modules.
      fs: { allow: [".", "../libs"] },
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
