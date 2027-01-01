/** The page build's walk: the built files of `bun run build:page` on a plain static server, no bridge. */
import { defineConfig, devices } from "@playwright/test";

const PORT = Number(process.env.PORT ?? 47931);

export default defineConfig({
  testDir: "e2e-page",
  workers: 1,
  reporter: [["list"]],
  timeout: 90_000,
  use: { baseURL: `http://127.0.0.1:${PORT}`, colorScheme: "dark" },
  projects: [
    // `films.example.net` is this machine (e2e-page/fixture.ts).
    { name: "chromium", use: { ...devices["Desktop Chrome"], launchOptions: { args: ["--host-resolver-rules=MAP films.example.net 127.0.0.1"] } } },
    { name: "firefox", use: { ...devices["Desktop Firefox"], launchOptions: { firefoxUserPrefs: { "network.dns.localDomains": "films.example.net" } } } },
  ],
  webServer: { command: "bun e2e-page/serve.ts", url: `http://127.0.0.1:${PORT}`, reuseExistingServer: false, env: { PORT: String(PORT) } },
});
