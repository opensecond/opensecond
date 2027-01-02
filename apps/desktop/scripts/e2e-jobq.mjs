import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import fsp from "node:fs/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const APP_ROOT = path.resolve(__dirname, "..");
const REPO_ROOT = path.resolve(APP_ROOT, "../..");
const RENDERER_DIR = path.join(APP_ROOT, "dist", "renderer");

const MIME_BY_EXT = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
};

function findBinary(name, envKey) {
  const candidates = [
    process.env[envKey],
    path.join(REPO_ROOT, "target", "release", name),
    path.join(REPO_ROOT, "target", "debug", name),
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  const whichRes = spawnSync("which", [name], { encoding: "utf8" });
  if (whichRes.status === 0 && whichRes.stdout.trim()) return whichRes.stdout.trim();
  throw new Error(`Could not locate ${name} binary; set ${envKey}.`);
}

function findChromiumExecutable() {
  if (process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH && fs.existsSync(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH)) {
    return process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
  }
  const cacheDir = path.join(os.homedir(), ".cache", "ms-playwright");
  if (fs.existsSync(cacheDir)) {
    const entries = fs
      .readdirSync(cacheDir)
      .filter((name) => name.startsWith("chromium-"))
      .sort()
      .reverse();
    for (const entry of entries) {
      const candidate = path.join(cacheDir, entry, "chrome-linux64", "chrome");
      if (fs.existsSync(candidate)) return candidate;
    }
  }
  for (const systemPath of ["/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome"]) {
    if (fs.existsSync(systemPath)) return systemPath;
  }
  return undefined;
}

function allocateFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") {
        srv.close(() => reject(new Error("Failed to resolve free TCP port.")));
        return;
      }
      const port = addr.port;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

function buildCleanServerEnv(tempRoot) {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k.startsWith("OPENSECOND_")) continue;
    if (v !== undefined) env[k] = v;
  }
  const homeDir = path.join(tempRoot, "home");
  fs.mkdirSync(homeDir, { recursive: true });
  env.HOME = homeDir;
  env.XDG_DATA_HOME = path.join(tempRoot, "xdg-data");
  env.XDG_STATE_HOME = path.join(tempRoot, "xdg-state");
  env.XDG_CONFIG_HOME = path.join(tempRoot, "xdg-config");
  return env;
}

async function waitForHealth(baseUrl, child) {
  const deadline = Date.now() + 25_000;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`opensecond-server exited unexpectedly with code ${child.exitCode}`);
    }
    try {
      const res = await fetch(`${baseUrl}/health`);
      if (res.ok) return;
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error("Timed out waiting for ephemeral opensecond-server /health.");
}

function startStaticAndProxyServer(apiTargetPort) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const rawUrl = req.url ?? "/";
      const pathname = rawUrl.split("?")[0] ?? "/";
      if (pathname.startsWith("/api/") || pathname === "/health" || pathname.startsWith("/uploads/")) {
        const headers = { ...req.headers, host: `127.0.0.1:${apiTargetPort}` };
        const proxyReq = http.request(
          { hostname: "127.0.0.1", port: apiTargetPort, path: rawUrl, method: req.method, headers },
          (proxyRes) => {
            res.writeHead(proxyRes.statusCode ?? 502, proxyRes.headers);
            proxyRes.pipe(res);
          },
        );
        proxyReq.on("error", (err) => {
          if (!res.headersSent) res.writeHead(502, { "Content-Type": "text/plain" });
          res.end(`Upstream error: ${err.message}`);
        });
        req.pipe(proxyReq);
        return;
      }
      const relPath = pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "");
      const safeTarget = path.resolve(RENDERER_DIR, relPath);
      const fileToServe =
        safeTarget.startsWith(RENDERER_DIR) && fs.existsSync(safeTarget) && fs.statSync(safeTarget).isFile()
          ? safeTarget
          : path.join(RENDERER_DIR, "index.html");
      const ext = path.extname(fileToServe).toLowerCase();
      res.writeHead(200, { "Content-Type": MIME_BY_EXT[ext] ?? "application/octet-stream" });
      fs.createReadStream(fileToServe).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("Could not bind static proxy server port."));
        return;
      }
      resolve({ server, port: addr.port });
    });
  });
}

function assert(cond, msg) {
  if (!cond) throw new Error(`Jobq Browser E2E Assertion Failed: ${msg}`);
}

async function run() {
  assert(fs.existsSync(path.join(RENDERER_DIR, "index.html")), "dist/renderer/index.html missing");
  const serverBin = findBinary("opensecond-server", "OPENSECOND_SERVER_BIN");
  const tempRoot = await fsp.mkdtemp(path.join(os.tmpdir(), "jobq-e2e-browser-"));
  const dbPath = path.join(tempRoot, "opensecond.db");
  const secretsDir = path.join(tempRoot, "secrets");
  await fsp.mkdir(secretsDir, { recursive: true, mode: 0o700 });
  const env = buildCleanServerEnv(tempRoot);

  const serverPort = await allocateFreePort();
  const serverBaseUrl = `http://127.0.0.1:${serverPort}`;
  const dbUrl = `sqlite://${dbPath}`;

  let serverLogs = "";
  const serverProc = spawn(
    serverBin,
    [
      "serve",
      "--listen",
      `127.0.0.1:${serverPort}`,
      "--database-url",
      dbUrl,
      "--secrets-dir",
      secretsDir,
      "--shutdown-grace",
      "1",
      "--drain-timeout",
      "1",
      "--log",
      "info",
    ],
    { env, cwd: tempRoot, stdio: ["ignore", "pipe", "pipe"] },
  );
  serverProc.stdout.on("data", (d) => {
    serverLogs += d.toString();
  });
  serverProc.stderr.on("data", (d) => {
    serverLogs += d.toString();
  });

  let webServer = null;
  let browser = null;
  const consoleErrors = [];
  const pageErrors = [];
  const unexpectedHttpErrors = [];

  try {
    await waitForHealth(serverBaseUrl, serverProc);

    const pairCli = spawnSync(serverBin, ["pair", "--json", "--database-url", dbUrl], {
      env,
      cwd: tempRoot,
      encoding: "utf8",
      timeout: 10_000,
    });
    assert(pairCli.status === 0, `opensecond-server pair failed: ${pairCli.stderr || pairCli.stdout}`);
    const parsedCode = JSON.parse(pairCli.stdout.trim()).code;

    const pairRes = await fetch(`${serverBaseUrl}/api/auth/pair`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code: parsedCode, name: "Jobq Browser E2E" }),
    });
    assert(pairRes.ok, `POST /api/auth/pair failed with HTTP ${pairRes.status}`);
    const paired = await pairRes.json();

    // 1. Verify Empty Core: jobq starts disabled -> GET /api/plugins/jobq/state returns 404.
    const disabledRes = await fetch(`${serverBaseUrl}/api/plugins/jobq/state`, {
      headers: { Authorization: `Bearer ${paired.access}` },
    });
    assert(disabledRes.status === 404, `Expected 404 when jobq disabled, got ${disabledRes.status}`);

    const bound = await startStaticAndProxyServer(serverPort);
    webServer = bound.server;
    const appOrigin = `http://127.0.0.1:${bound.port}`;

    const executablePath = findChromiumExecutable();
    browser = await chromium.launch({
      ...(executablePath ? { executablePath } : {}),
      headless: true,
      args: ["--no-sandbox"],
    });
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    await context.addInitScript(
      (session) => {
        window.sessionStorage.setItem("opensecond.e2e.session", JSON.stringify(session));
      },
      {
        serverUrl: appOrigin,
        accessToken: paired.access,
        refreshToken: paired.refresh ?? null,
        deviceId: paired.device ?? null,
      },
    );

    const page = await context.newPage();
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => {
      pageErrors.push(`${err.message}\n${err.stack ?? ""}`);
    });
    page.on("response", (res) => {
      if (res.url().includes("/api/") && res.status() >= 400) {
        unexpectedHttpErrors.push(`${res.status()} ${res.url()}`);
      }
    });

    await page.goto(appOrigin, { waitUntil: "domcontentloaded" });
    await page.getByTestId("composer-input").waitFor({ timeout: 15_000 });
    await page.waitForTimeout(500);

    // 2. Assert Job Queue is absent from sidebar while disabled.
    const jobqNavBefore = await page.getByTestId("sidebar-nav-jobq").count();
    assert(jobqNavBefore === 0, "sidebar-nav-jobq must be absent while jobq extension is disabled");

    // 3. Open Settings -> Extensions and toggle Job Queue ON live (zero reload!).
    await page.getByTestId("sidebar-nav-me").click();
    const extTab = page.getByRole("button", { name: /^Extensions$/i }).first();
    await extTab.waitFor({ timeout: 8_000 });
    await extTab.click();
    await page.getByTestId("settings-extensions-pane").waitFor({ timeout: 8_000 });

    const jobqRow = page.getByTestId("extension-row-jobq");
    await jobqRow.waitFor({ timeout: 8_000 });
    const toggleSwitch = jobqRow.getByRole("switch");
    await toggleSwitch.click();

    // 4. Assert Job Queue nav button appears live without reload, then open it!
    await page.getByTestId("sidebar-nav-jobq").waitFor({ timeout: 10_000 });
    await page.getByTestId("sidebar-nav-jobq").click();
    await page.getByTestId("jobq-board-page").waitFor({ timeout: 10_000 });
    await page.getByTestId("jobq-summary-line").waitFor({ timeout: 10_000 });

    // 5. Submit a job through the UI form, inspect "why not elsewhere", pause lane, cancel job.
    await page.getByTestId("jobq-open-submit").click();
    await page.getByTestId("jobq-submit-form").waitFor({ timeout: 5_000 });
    await page.getByTestId("jobq-cmd-input").fill("cargo test -p opensecond-core");
    await page.getByTestId("jobq-submit-btn").click();

    const waitingRow = page.locator('[data-testid^="jobq-waiting-"]').first();
    await waitingRow.waitFor({ timeout: 10_000 });
    const rowTestId = await waitingRow.getAttribute("data-testid");
    const jobId = String(rowTestId).replace(/^jobq-waiting-/, "");

    // Open "why not elsewhere" popover if present
    const whyBtn = page.getByTestId(`jobq-why-btn-${jobId}`);
    if ((await whyBtn.count()) > 0) {
      await whyBtn.click();
      await page.getByTestId(`jobq-why-popover-${jobId}`).waitFor({ timeout: 5_000 });
    }

    // Pause and resume lane
    const laneChip = page.getByTestId("jobq-lane-default");
    await laneChip.waitFor({ timeout: 5_000 });
    await laneChip.click();
    await page.waitForFunction(() => document.querySelector('[data-testid="jobq-lane-default"]')?.textContent?.includes("Resume"), {
      timeout: 5_000,
    });
    await laneChip.click();

    // Cancel the queued job
    await page.getByTestId(`jobq-cancel-${jobId}`).click();
    await page.waitForFunction((id) => !document.querySelector(`[data-testid="jobq-waiting-${id}"]`), jobId, { timeout: 8_000 });

    // Open log viewer drawer from the History row
    const logBtn = page.getByRole("button", { name: /^Log$/ }).first();
    await logBtn.waitFor({ timeout: 8_000 });
    await logBtn.click();
    await page.getByTestId("jobq-log-drawer").waitFor({ timeout: 8_000 });

    // 6. Toggle Job Queue OFF live and verify sidebar button disappears immediately!
    await page.getByTestId("sidebar-nav-me").click();
    await extTab.waitFor({ timeout: 8_000 });
    await extTab.click();
    await page.getByTestId("extension-row-jobq").getByRole("switch").click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="sidebar-nav-jobq"]'), { timeout: 8_000 });

    assert(consoleErrors.length === 0, `Browser console errors: ${JSON.stringify(consoleErrors)}`);
    assert(pageErrors.length === 0, `Browser page errors: ${JSON.stringify(pageErrors)}`);
    assert(unexpectedHttpErrors.length === 0, `Unexpected HTTP errors: ${JSON.stringify(unexpectedHttpErrors)}`);

    console.log(
      JSON.stringify({
        ok: true,
        verified: [
          "disabled_404_and_absent_nav",
          "live_toggle_on_zero_reload",
          "jobq_board_renders",
          "ui_submit_waiting_blocker_popover",
          "lane_pause_resume",
          "job_cancel",
          "live_toggle_off_hides_nav",
        ],
        consoleErrors: 0,
        pageErrors: 0,
        unexpectedHttpErrors: 0,
      }),
    );
  } catch (err) {
    console.error("consoleErrors:", JSON.stringify(consoleErrors));
    console.error("pageErrors:", JSON.stringify(pageErrors));
    console.error("unexpectedHttpErrors:", JSON.stringify(unexpectedHttpErrors));
    console.error("Server logs tail:\n", serverLogs.slice(-2000));
    throw err;
  } finally {
    if (browser) await browser.close();
    if (webServer) webServer.close();
    if (serverProc.exitCode === null) serverProc.kill("SIGTERM");
    await fsp.rm(tempRoot, { recursive: true, force: true }).catch(() => undefined);
  }
}

run().catch((err) => {
  console.error(err);
  process.exit(1);
});
