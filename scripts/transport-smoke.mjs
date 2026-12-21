#!/usr/bin/env node
// Exercise SSH/SFTP with generated keys and a disposable loopback sshd.
import { spawn } from "node:child_process";
import {
  constants,
  mkdtemp,
  open,
  readFile,
  realpath,
  rm,
  symlink,
  writeFile,
  access,
  cp,
} from "node:fs/promises";
import { createConnection, createServer } from "node:net";
import { constants as osConstants, tmpdir, userInfo } from "node:os";
import { dirname, isAbsolute, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const arguments_ = process.argv.slice(2);
if (
  arguments_.length !== 2 ||
  arguments_[0] !== "--sshd" ||
  !isAbsolute(arguments_[1])
) {
  console.error(
    "Usage: node scripts/transport-smoke.mjs --sshd /absolute/path/to/sshd",
  );
  process.exitCode = 2;
} else if (process.platform === "win32") {
  console.error("The disposable sshd fixture requires macOS or Linux.");
  process.exitCode = 2;
} else {
  await main(arguments_[1]);
}

async function main(sshd) {
  const project = dirname(dirname(fileURLToPath(import.meta.url)));
  const backend = join(project, "src-tauri");
  const runtime = join(backend, "resources", "ssh");
  const keygen = join(runtime, "ssh-keygen");
  const children = new Set();
  let fixture = null;
  let sftpAliasDirectory = null;
  let serverLog = null;
  let signal = null;
  let interrupt;
  const interrupted = new Promise((resolve) => {
    interrupt = resolve;
  });
  const signalHandlers = new Map();
  let failure = null;
  let exitCode = 0;

  function checkInterrupted() {
    if (signal !== null) throw new Error(`Interrupted by ${signal}`);
  }

  function terminate(record, requestedSignal) {
    if (record.child.pid === undefined || record.result !== null) return;
    try {
      process.kill(-record.child.pid, requestedSignal);
    } catch (error) {
      if (error.code !== "ESRCH") throw error;
    }
  }

  function start(program, args, options = {}) {
    checkInterrupted();
    const child = spawn(program, args, {
      cwd: backend,
      stdio: "inherit",
      detached: true,
      shell: false,
      ...options,
    });
    const record = { child, result: null, error: null, completed: null };
    record.completed = new Promise((resolve) => {
      child.on("error", (error) => {
        record.error = error;
      });
      child.once("close", (code, childSignal) => {
        record.result = { code, signal: childSignal, error: record.error };
        children.delete(record);
        resolve(record.result);
      });
    });
    children.add(record);
    return record;
  }

  async function run(program, args, options) {
    const record = start(program, args, options);
    const result = await Promise.race([record.completed, interrupted]);
    checkInterrupted();
    if (result.error !== null) throw result.error;
    if (result.code !== 0) {
      const error = new Error(
        `${program} exited with ${result.signal === null ? `code ${result.code}` : result.signal}`,
      );
      error.exitCode = result.code === null ? 1 : result.code;
      throw error;
    }
  }

  async function waitForServer(server, port) {
    const deadline = performance.now() + 5_000;
    while (performance.now() < deadline) {
      checkInterrupted();
      if (server.result !== null) {
        if (server.result.error !== null) throw server.result.error;
        throw new Error("Disposable sshd exited before accepting connections");
      }
      const ready = await Promise.race([
        probePort(port),
        server.completed.then(() => false),
        interrupted.then(() => false),
      ]);
      checkInterrupted();
      if (ready) return;
      await Promise.race([delay(50), interrupted]);
    }
    throw new Error("Disposable sshd did not become ready within five seconds");
  }

  async function waitForChildren(records, milliseconds) {
    let timer;
    const expired = new Promise((resolve) => {
      timer = setTimeout(() => resolve(false), milliseconds);
    });
    try {
      return await Promise.race([
        Promise.all(records.map((record) => record.completed)).then(() => true),
        expired,
      ]);
    } finally {
      clearTimeout(timer);
    }
  }

  async function stopChildren() {
    const records = [...children];
    const errors = [];
    for (const record of records) {
      try {
        terminate(record, "SIGTERM");
      } catch (error) {
        errors.push(error);
      }
    }
    if (records.length > 0 && !(await waitForChildren(records, 10_000))) {
      for (const record of children) {
        try {
          terminate(record, "SIGKILL");
        } catch (error) {
          errors.push(error);
        }
      }
      if (!(await waitForChildren(records, 3_000)))
        errors.push(new Error("Fixture processes did not exit after SIGKILL"));
    }
    if (errors.length > 0)
      throw new AggregateError(errors, "Could not stop all fixture processes");
  }

  for (const name of ["SIGINT", "SIGTERM", "SIGHUP"]) {
    const handler = () => {
      if (signal === null) {
        signal = name;
        interrupt();
      } else {
        for (const record of children) {
          try {
            terminate(record, "SIGKILL");
          } catch (error) {
            console.error(
              `Could not terminate fixture process: ${error.message}`,
            );
          }
        }
      }
    };
    signalHandlers.set(name, handler);
    process.on(name, handler);
  }

  try {
    await access(sshd, constants.X_OK);
    await run("cargo", ["build", "--locked", "--offline", "--bin", "termfaro"]);
    checkInterrupted();
    fixture = await mkdtemp(join(tmpdir(), "termfaro-transport-"));
    fixture = await realpath(fixture);
    let sftpDirectory = fixture;
    if (/[ \t'"\\]/.test(fixture)) {
      // OpenSSH 9.9 rebuilds Subsystem argv, then splits internal-sftp on spaces
      // without parsing quotes. A private alias preserves the real initial directory.
      sftpAliasDirectory = await mkdtemp(
        join(await realpath("/tmp"), "termfaro-sftp-"),
      );
      if (/[ \t'"\\]/.test(sftpAliasDirectory))
        throw new Error(
          "The system /tmp path cannot be passed to internal-sftp",
        );
      sftpDirectory = join(sftpAliasDirectory, "root");
      await symlink(fixture, sftpDirectory, "dir");
    }
    for (const key of ["host_key", "client_key"]) {
      await run(keygen, [
        "-q",
        "-t",
        "ed25519",
        "-N",
        "",
        "-f",
        join(fixture, key),
      ]);
    }
    const passphrase = "termfaro-fixture-passphrase";
    const encryptedKey = join(fixture, "encrypted_client_key");
    await run(keygen, [
      "-q",
      "-t",
      "ed25519",
      "-N",
      passphrase,
      "-f",
      encryptedKey,
    ]);
    await writeFile(
      join(fixture, "authorized_keys"),
      (await readFile(join(fixture, "client_key.pub"), "utf8")) +
        (await readFile(`${encryptedKey}.pub`, "utf8")),
      { mode: 0o600 },
    );
    const port = await reservePort();
    checkInterrupted();
    const username = userInfo().username;
    const config = join(fixture, "sshd_config");
    await writeFile(
      config,
      `Port ${port}
ListenAddress 127.0.0.1
HostKey ${sshdValue(join(fixture, "host_key"))}
PidFile ${sshdValue(join(fixture, "sshd.pid"))}
AuthorizedKeysFile ${sshdValue(join(fixture, "authorized_keys"))}
StrictModes no
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
PermitRootLogin no
PrintMotd no
AllowUsers ${sshdValue(username)}
Subsystem sftp internal-sftp -d ${sshdValue(sftpDirectory)}
`,
      { mode: 0o600 },
    );
    const publicKey = (
      await readFile(join(fixture, "host_key.pub"), "utf8")
    ).trim();
    await writeFile(
      join(fixture, "known_hosts"),
      `[127.0.0.1]:${port} ${publicKey}\n`,
      { mode: 0o600 },
    );
    serverLog = join(fixture, "sshd.log");
    const output = await open(serverLog, "w", 0o600);
    let server;
    try {
      server = start(sshd, ["-D", "-e", "-f", config], {
        stdio: ["ignore", output.fd, output.fd],
      });
    } finally {
      await output.close();
    }
    await waitForServer(server, port);
    const jumpPort = await reservePort();
    const jumpConfig = join(fixture, "sshd_jump_config");
    await writeFile(
      jumpConfig,
      (await readFile(config, "utf8"))
        .replace(`Port ${port}\n`, `Port ${jumpPort}\n`)
        .replace(
          sshdValue(join(fixture, "sshd.pid")),
          sshdValue(join(fixture, "sshd-jump.pid")),
        ),
      { mode: 0o600 },
    );
    const jumpServer = start(sshd, ["-D", "-e", "-f", jumpConfig], {
      stdio: ["ignore", "ignore", "inherit"],
    });
    await waitForServer(jumpServer, jumpPort);
    await writeFile(
      join(fixture, "known_hosts"),
      `[127.0.0.1]:${port} ${publicKey}\n[127.0.0.1]:${jumpPort} ${publicKey}\n`,
      { mode: 0o600 },
    );
    const isolatedRuntime = join(fixture, "Bundled SSH runtime");
    await cp(runtime, isolatedRuntime, { recursive: true });
    const clientConfig = join(fixture, "client_config");
    await writeFile(
      clientConfig,
      `Host *
  User ${sshdValue(username)}
  IdentityFile ${sshdValue(join(fixture, "client_key"))}
  UserKnownHostsFile ${sshdValue(join(fixture, "known_hosts"))}
  GlobalKnownHostsFile none
  IdentityAgent none
  IdentitiesOnly yes
  StrictHostKeyChecking yes
  BatchMode yes
  ConnectTimeout 5
`,
      { mode: 0o600 },
    );
    const isolated = { env: { ...process.env, PATH: isolatedRuntime } };
    await run(
      "ssh",
      [
        "-F",
        clientConfig,
        "-J",
        `${username}@127.0.0.1:${jumpPort}`,
        "-p",
        String(port),
        "127.0.0.1",
        "printf termfaro-bundled-jump-ok",
      ],
      isolated,
    );
    const input = join(fixture, "bundled_input");
    const remote = join(fixture, "bundled_remote");
    const downloadPath = join(fixture, "bundled_output");
    const payload =
      "Bundled OpenSSH, isolated PATH, application path with spaces.\n";
    await writeFile(input, payload, { mode: 0o600 });
    const copyArgs = ["-F", clientConfig, "-S", "ssh", "-P", String(port)];
    await run("scp", [...copyArgs, input, `127.0.0.1:${remote}`], isolated);
    await run(
      "scp",
      [...copyArgs, `127.0.0.1:${remote}`, downloadPath],
      isolated,
    );
    if ((await readFile(downloadPath, "utf8")) !== payload)
      throw new Error("Bundled SCP roundtrip did not preserve file contents");
    const batch = join(fixture, "sftp_batch");
    await writeFile(batch, "pwd\nquit\n", { mode: 0o600 });
    await run(
      "sftp",
      [
        "-F",
        clientConfig,
        "-S",
        "ssh",
        "-P",
        String(port),
        "-b",
        batch,
        "127.0.0.1",
      ],
      isolated,
    );
    console.log(
      "Bundled SSH/ProxyJump/SCP/SFTP passed with an isolated PATH and a runtime path containing spaces.",
    );
    await run(
      "cargo",
      [
        "test",
        "--locked",
        "--offline",
        "--",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
      ],
      {
        env: {
          ...process.env,
          TERMFARO_TEST_FIXTURE: fixture,
          TERMFARO_TEST_PORT: String(port),
          TERMFARO_TEST_USER: username,
          TERMFARO_TEST_ENCRYPTED_KEY: encryptedKey,
          TERMFARO_TEST_PASSPHRASE: passphrase,
          TERMFARO_TEST_ASKPASS_EXE: join(backend, "target", "debug", "termfaro"),
        },
      },
    );
  } catch (error) {
    failure = error;
    exitCode = Number.isInteger(error.exitCode) ? error.exitCode : 1;
  } finally {
    try {
      await stopChildren();
    } catch (error) {
      console.error(error);
      exitCode = 1;
    }
    if (failure !== null) {
      console.error(failure.message);
      if (serverLog !== null) {
        try {
          const log = await readFile(serverLog, "utf8");
          if (log.length > 0) console.error(log.trimEnd());
        } catch (error) {
          console.error(`Could not read fixture sshd log: ${error.message}`);
        }
      }
    }
    if (sftpAliasDirectory !== null) {
      try {
        await rm(sftpAliasDirectory, { recursive: true });
      } catch (error) {
        console.error(
          `Could not remove SFTP alias ${sftpAliasDirectory}: ${error.message}`,
        );
        exitCode = 1;
      }
    }
    if (fixture !== null) {
      try {
        await rm(fixture, { recursive: true });
      } catch (error) {
        console.error(`Could not remove fixture ${fixture}: ${error.message}`);
        exitCode = 1;
      }
    }
    for (const [name, handler] of signalHandlers) process.off(name, handler);
  }
  process.exitCode =
    signal === null ? exitCode : 128 + osConstants.signals[signal];
}

function sshdValue(value) {
  if (/[\0\r\n]/.test(value))
    throw new Error(
      "sshd fixture paths and account names cannot contain NUL or newlines",
    );
  return `"${value.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"`;
}

async function reservePort() {
  const reservation = createServer();
  try {
    await new Promise((resolve, reject) => {
      reservation.once("error", reject);
      reservation.listen(0, "127.0.0.1", resolve);
    });
    const address = reservation.address();
    if (address === null || typeof address === "string")
      throw new Error("Could not reserve a loopback TCP port");
    return address.port;
  } finally {
    if (reservation.listening)
      await new Promise((resolve, reject) =>
        reservation.close((error) => (error ? reject(error) : resolve())),
      );
  }
}

function probePort(port) {
  return new Promise((resolve) => {
    const socket = createConnection({ host: "127.0.0.1", port });
    let settled = false;
    const finish = (connected) => {
      if (settled) return;
      settled = true;
      socket.destroy();
      resolve(connected);
    };
    socket.once("connect", () => finish(true));
    socket.once("error", () => finish(false));
    socket.setTimeout(100, () => finish(false));
  });
}
