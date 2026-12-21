#!/usr/bin/env node
import { spawn } from 'node:child_process';
import { mkdtemp, readdir, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { once } from 'node:events';

const ios = dirname(dirname(fileURLToPath(import.meta.url)));
if (process.platform !== 'darwin') throw new Error('This native Swift CLI test requires macOS; it never launches a simulator.');
const scratch = await mkdtemp(join(tmpdir(), 'termfaro-ios-ssh-'));
let server;
const children = new Set();
let interrupted;
const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
const stop = signal => {
  const force = interrupted !== undefined;
  interrupted = signal;
  for (const child of children) child.kill(force ? 'SIGKILL' : 'SIGTERM');
};
const signalHandlers = new Map(signals.map(signal => [signal, () => stop(signal)]));
for (const [signal, handler] of signalHandlers) process.on(signal, handler);
async function run(command, args, options = {}) {
  if (interrupted) throw new Error(`Interrupted by ${interrupted}`);
  const child = spawn(command, args, { stdio: 'inherit', shell: false, ...options });
  children.add(child);
  try {
    const [code, signal] = await once(child, 'exit');
    if (code !== 0) throw new Error(`${command} failed (${signal ?? code})`);
  } finally { children.delete(child); }
}
try {
  const build = join(ios, '.build', 'cssh2');
  // This CLI links individual C objects from the native SwiftPM build layout.
  await run('swift', ['build', '--build-system', 'native', '--package-path', join(ios, 'Packages', 'CSSH2'), '--scratch-path', build]);
  const architecture = process.arch === 'arm64' ? 'arm64' : 'x86_64';
  const debug = join(build, `${architecture}-apple-macosx`, 'debug');
  const objects = (await readdir(join(debug, 'CSSH2.build', 'src'))).filter(name => name.endsWith('.o')).map(name => join(debug, 'CSSH2.build', 'src', name));
  const binary = join(scratch, 'SSHSmoke');
  await run('xcrun', ['swiftc', '-parse-as-library', '-swift-version', '5', '-module-cache-path', join(scratch, 'modules'),
    '-I', join(debug, 'CSSH2.build'), '-F', debug, '-framework', 'OpenSSL', '-lz', '-Xlinker', '-rpath', '-Xlinker', debug,
    ...['Models.swift', 'EncryptedStore.swift', 'TransferProtocol.swift', 'SSHClient.swift'].map(name => join(ios, 'Sources', name)),
    join(ios, 'Tests', 'SSHSmoke.swift'), ...objects, '-o', binary]);
  await run('/usr/bin/ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-f', join(scratch, 'host-key')]);
  await run('/usr/bin/ssh-keygen', ['-q', '-t', 'ed25519', '-a', '4', '-N', 'fixture-passphrase', '-f', join(scratch, 'user-key')]);
  // The SSH server is test-only. No npm code is bundled into the application.
  let ssh2 = process.env.TERMFARO_SSH2_TEST_MODULE;
  if (!ssh2) {
    await run('npm', ['install', '--prefix', join(scratch, 'npm'), '--ignore-scripts', '--no-audit', '--no-fund', '--package-lock=false', 'ssh2@1.17.0']);
    ssh2 = join(scratch, 'npm', 'node_modules', 'ssh2');
  }
  server = spawn(process.execPath, [join(ios, 'Tests', 'ssh-server.cjs'), resolve(ssh2), scratch], { stdio: ['ignore', 'pipe', 'inherit'], shell: false });
  children.add(server);
  const port = await new Promise((accept, reject) => {
    const timeout = setTimeout(() => reject(new Error('SSH fixture did not start')), 10_000);
    let output = '';
    server.on('error', reject);
    server.once('exit', code => reject(new Error(`SSH fixture exited early: ${code}`)));
    server.stdout.on('data', chunk => {
      output += chunk;
      if (output.includes('\n')) {
        try { accept(JSON.parse(output.split('\n')[0]).port); clearTimeout(timeout); }
        catch (error) { reject(error); }
      }
    });
  });
  await run(binary, [String(port), scratch]);
  const stats = JSON.parse(await readFile(join(scratch, 'stats.json'), 'utf8'));
  if (stats.active !== 0 || stats.authenticated !== 2) throw new Error(`SSH fixture leaked connections: ${JSON.stringify(stats)}`);
} finally {
  if (server && server.exitCode === null && server.signalCode === null) {
    server.kill('SIGTERM');
    const timeout = setTimeout(() => server.kill('SIGKILL'), 3000);
    await once(server, 'exit');
    clearTimeout(timeout);
  }
  if (server) children.delete(server);
  for (const [signal, handler] of signalHandlers) process.removeListener(signal, handler);
  await rm(scratch, { recursive: true, force: true });
}
