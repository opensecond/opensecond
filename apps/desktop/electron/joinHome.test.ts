import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it, vi } from "vitest";

import type { AccountLinkedMachine } from "../src/shared/ipc.ts";
import { findRunnerBinary, joinFailure, joinHomeAsDevice, runnerJoinArgs } from "./joinHome.ts";
import { installRunner, runnerAssetName, sumFor, sumsComment } from "./runnerInstall.ts";

const home: AccountLinkedMachine = {
  id: "homeid",
  publicKey: "home-key",
  name: "Studio Mac",
  relayUrl: "wss://relay.example/v1/sealed/homeid",
  connected: true,
  lastSeen: null,
  linkedAt: 1,
  role: "home",
};

describe("joining a Home as a Device", () => {
  it("finds the worker in the app, beside it, by its variable, then where its installer puts it", () => {
    const found = (present: string[]) =>
      findRunnerBinary({
        platform: "linux",
        exePath: "/opt/OpenSecond/opensecond",
        resourcesPath: "/opt/OpenSecond/resources",
        homeDir: "/u/person",
        env: { OPENSECOND_RUNNER_BIN: "/custom/opensecond-runner" },
        isExecutableFile: (target) => present.includes(target),
      });
    expect(found(["/opt/OpenSecond/resources/bin/opensecond-runner", "/u/person/.local/bin/opensecond-runner"])).toBe(
      "/opt/OpenSecond/resources/bin/opensecond-runner",
    );
    expect(found(["/custom/opensecond-runner", "/u/person/.local/bin/opensecond-runner"])).toBe("/custom/opensecond-runner");
    expect(found(["/u/person/.local/bin/opensecond-runner"])).toBe("/u/person/.local/bin/opensecond-runner");
    expect(found([])).toBeNull();
  });

  it("never puts the account token on the command line", () => {
    const args = runnerJoinArgs(home, "/data/machine.key", "Laptop");
    expect(args).toEqual([
      "join",
      "--relay-url",
      home.relayUrl,
      "--home-key",
      "home-key",
      "--machine-key",
      "/data/machine.key",
      "--device-name",
      "Laptop",
    ]);

    const regionalId = "a".repeat(32);
    const regionalArgs = runnerJoinArgs(
      { ...home, id: regionalId, gatewayUrl: "https://eu-central.relay.example", region: "eu-central" },
      "/data/machine.key",
      "Laptop",
    );
    expect(regionalArgs[2]).toBe(`wss://eu-central.relay.example/v1/sealed/${regionalId}`);
  });

  it("runs the worker's join with the token on its input, and reads its answer", async () => {
    const joiner = vi.fn(() =>
      Promise.resolve({ ok: true, stdout: "Joined your Home as laptop; this runner reaches it through the relay.\n", stderr: "" }),
    );
    const result = await joinHomeAsDevice({
      home,
      token: "secret-token",
      machineKeyPath: "/data/machine.key",
      resolveRunner: () => Promise.resolve("/bin/opensecond-runner"),
      joiner,
      name: "Laptop",
    });
    expect(result).toEqual({ status: "joined", message: "This computer joined Studio Mac.", workerName: "laptop" });
    expect(joiner).toHaveBeenCalledWith("/bin/opensecond-runner", runnerJoinArgs(home, "/data/machine.key", "Laptop"), "secret-token");
  });

  it("says why a join failed, and what is left when nothing can run here", async () => {
    const failed = await joinHomeAsDevice({
      home,
      token: "t",
      machineKeyPath: "k",
      resolveRunner: () => Promise.resolve("/bin/opensecond-runner"),
      joiner: () => Promise.resolve({ ok: false, stdout: "", stderr: "error: This Home belongs to another account.\n" }),
    });
    expect(failed).toEqual({ status: "failed", message: "This Home belongs to another account." });
    const none = await joinHomeAsDevice({ home, token: "t", machineKeyPath: "k", resolveRunner: () => Promise.resolve(null) });
    expect(none.status).toBe("linked");
    const broken = await joinHomeAsDevice({
      home,
      token: "t",
      machineKeyPath: "k",
      resolveRunner: () => Promise.reject(new Error("The worker download couldn't be verified.")),
    });
    expect(broken).toMatchObject({ status: "linked" });
    expect(broken.message).toContain("couldn't be verified");
    expect(joinFailure({ ok: false, stdout: "", stderr: "" })).toContain("couldn't join");
  });
});

describe("fetching the worker for this release", () => {
  it("names this computer's archive, or none", () => {
    expect(runnerAssetName("0.1.0-alpha.15", "darwin", "arm64")).toBe("opensecond-runner-0.1.0-alpha.15-macos-arm64.tar.gz");
    expect(runnerAssetName("0.1.0-alpha.15", "linux", "x64")).toBe("opensecond-runner-0.1.0-alpha.15-linux-x64.tar.gz");
    expect(runnerAssetName("0.1.0-alpha.15", "win32", "x64")).toBe("opensecond-runner-0.1.0-alpha.15-windows-x64.zip");
    expect(runnerAssetName("0.1.0-alpha.15", "win32", "arm64")).toBeNull();
    expect(runnerAssetName("0.1.0-alpha.15", "linux", "ia32")).toBeNull();
    expect(sumsComment("0.1.0-alpha.15")).toBe("opensecond 0.1.0-alpha.15 SHA256SUMS");
  });

  it("reads a sum for exactly the file named", () => {
    const sum = "a".repeat(64);
    const sums = `${"b".repeat(64)}  opensecond-runner-1-linux-x64.tar.gz.sig\n${sum}  opensecond-runner-1-linux-x64.tar.gz\n`;
    expect(sumFor(sums, "opensecond-runner-1-linux-x64.tar.gz")).toBe(sum);
    expect(sumFor(sums, "other")).toBeNull();
  });

  it("refuses checksums the update key didn't sign, and installs nothing", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "worker-test-"));
    const unpack = vi.fn(() => true);
    const fetchImpl = vi.fn((url: string) =>
      Promise.resolve(
        new Response(
          url.endsWith(".minisig") ? "untrusted comment: x\nnot a signature\ntrusted comment: y\nnope\n" : `${"a".repeat(64)}  x\n`,
        ),
      ),
    ) as unknown as typeof fetch;
    await expect(installRunner({ version: "0.1.0", platform: "linux", arch: "x64", dir, fetchImpl, unpack })).rejects.toThrow(
      "couldn't be verified",
    );
    expect(unpack).not.toHaveBeenCalled();
    expect(fs.readdirSync(dir)).toEqual([]);
    fs.rmSync(dir, { recursive: true, force: true });
  });
});
