const { Server, utils } = require(process.argv[2]);
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const directory = process.argv[3];
const root = path.join(directory, 'remote');
fs.mkdirSync(path.join(root, 'folder'), { recursive: true });
fs.writeFileSync(path.join(root, 'seed.txt'), 'original-seed');
const { STATUS_CODE: status, OPEN_MODE: mode } = utils.sftp;
const publicKey = utils.parseKey(fs.readFileSync(path.join(directory, 'user-key.pub')));
const stats = { active: 0, authenticated: 0, authRequests: 0 };
const record = () => fs.writeFileSync(path.join(directory, 'stats.json'), JSON.stringify(stats));
record();
function resolve(remote) {
  const target = path.resolve(root, '.' + (remote.startsWith('/') ? remote : '/' + remote));
  assert(target === root || target.startsWith(root + path.sep));
  return target;
}
function attributes(value) {
  return { mode: value.mode, uid: value.uid, gid: value.gid, size: value.size,
    atime: Math.floor(value.atimeMs / 1000), mtime: Math.floor(value.mtimeMs / 1000) };
}
function sftpServer(sftp) {
  const handles = new Map(); let next = 0;
  const give = (id, entry) => { const token = Buffer.alloc(4); token.writeUInt32BE(++next); handles.set(next, entry); sftp.handle(id, token); };
  const entry = (token) => handles.get(token.readUInt32BE());
  const fail = (id, error) => sftp.status(id, error.code === 'ENOENT' ? status.NO_SUCH_FILE : status.FAILURE, error.message);
  sftp.on('OPEN', (id, remote, flags) => {
    try {
      let openFlags = flags & mode.WRITE ? fs.constants.O_WRONLY : fs.constants.O_RDONLY;
      if (flags & mode.CREAT) openFlags |= fs.constants.O_CREAT;
      if (flags & mode.EXCL) openFlags |= fs.constants.O_EXCL;
      if (flags & mode.TRUNC) openFlags |= fs.constants.O_TRUNC;
      give(id, { fd: fs.openSync(resolve(remote), openFlags, 0o600) });
    } catch (error) { fail(id, error); }
  });
  sftp.on('CLOSE', (id, token) => {
    try { const handle = entry(token); if (handle.fd !== undefined) fs.closeSync(handle.fd); handles.delete(token.readUInt32BE()); sftp.status(id, status.OK); }
    catch (error) { fail(id, error); }
  });
  sftp.on('READ', (id, token, offset, length) => {
    try { const bytes = Buffer.alloc(Math.min(length, 65536)); const count = fs.readSync(entry(token).fd, bytes, 0, bytes.length, offset); if (count) sftp.data(id, bytes.subarray(0, count)); else sftp.status(id, status.EOF); }
    catch (error) { fail(id, error); }
  });
  sftp.on('WRITE', (id, token, offset, bytes) => {
    try { assert.equal(fs.writeSync(entry(token).fd, bytes, 0, bytes.length, offset), bytes.length); sftp.status(id, status.OK); }
    catch (error) { fail(id, error); }
  });
  sftp.on('OPENDIR', (id, remote) => {
    try { const target = resolve(remote); give(id, { names: fs.readdirSync(target).map(name => ({ filename: name, longname: name, attrs: attributes(fs.lstatSync(path.join(target, name))) })) }); }
    catch (error) { fail(id, error); }
  });
  sftp.on('READDIR', (id, token) => {
    try { const handle = entry(token); if (handle.names.length) { sftp.name(id, handle.names); handle.names = []; } else sftp.status(id, status.EOF); }
    catch (error) { fail(id, error); }
  });
  for (const operation of ['STAT', 'LSTAT']) sftp.on(operation, (id, remote) => {
    try { sftp.attrs(id, attributes(fs.lstatSync(resolve(remote)))); } catch (error) { fail(id, error); }
  });
  sftp.on('FSTAT', (id, token) => {
    try { sftp.attrs(id, attributes(fs.fstatSync(entry(token).fd))); } catch (error) { fail(id, error); }
  });
  sftp.on('REALPATH', (id, remote) => {
    try {
      const base = fs.realpathSync(root);
      const target = fs.realpathSync(resolve(remote));
      assert(target === base || target.startsWith(base + path.sep));
      const filename = '/' + path.relative(base, target).split(path.sep).join('/');
      sftp.name(id, [{ filename, longname: filename, attrs: attributes(fs.lstatSync(target)) }]);
    } catch (error) { fail(id, error); }
  });
  sftp.on('RENAME', (id, from, to) => {
    try { fs.linkSync(resolve(from), resolve(to)); fs.unlinkSync(resolve(from)); sftp.status(id, status.OK); }
    catch (error) { fail(id, error); }
  });
  sftp.on('REMOVE', (id, remote) => {
    try { fs.unlinkSync(resolve(remote)); sftp.status(id, status.OK); } catch (error) { fail(id, error); }
  });
  sftp.on('close', () => { for (const handle of handles.values()) if (handle.fd !== undefined) fs.closeSync(handle.fd); handles.clear(); });
}
const server = new Server({ hostKeys: [fs.readFileSync(path.join(directory, 'host-key'))] }, client => {
  ++stats.active; record();
  let keyAccepted = false;
  client.on('authentication', context => {
    ++stats.authRequests; record();
    if (context.username === 'keyotp') {
      if (context.method === 'publickey' && context.key.data.equals(publicKey.getPublicSSH())) {
        if (!context.signature) return context.accept();
        if (publicKey.verify(context.blob, context.signature, context.hashAlgo) === true) { keyAccepted = true; return context.reject(['keyboard-interactive'], true); }
      }
      if (context.method === 'keyboard-interactive' && keyAccepted) {
        return context.prompt([{ prompt: 'OTP 1:', echo: false }], 'First factor', 'Original instruction', answers => {
          if (answers[0] !== '123456') return context.reject();
          context.prompt([{ prompt: 'OTP 2:', echo: false }, { prompt: 'Label:', echo: true }], 'Second factor', 'Second instruction', answers => {
            if (answers[0] === '654321' && answers[1] === 'device') context.accept(); else context.reject();
          });
        });
      }
      return context.reject(keyAccepted ? ['keyboard-interactive'] : ['publickey']);
    }
    if (context.method === 'keyboard-interactive') {
      if (context.username === 'otp') return context.prompt([{ prompt: 'Password:', echo: false }, { prompt: 'OTP 1:', echo: false }], 'Password and OTP', '', answers => {
        if (answers[0] === 'saved-password' && answers[1] === '123456') context.accept(); else context.reject();
      });
      if (context.username === 'cancel') return context.prompt([{ prompt: 'Cancel this:', echo: false }], '', '', () => context.reject());
    }
    context.reject(['keyboard-interactive']);
  });
  client.on('ready', () => {
    ++stats.authenticated; record();
    client.on('session', accept => {
      const session = accept(); let channel;
      session.on('pty', accept => accept());
      session.on('window-change', (accept, reject, size) => { if (accept) accept(); if (channel) channel.write(`SIZE:${size.cols}x${size.rows}`); });
      session.on('shell', accept => {
        channel = accept(); channel.write('READY');
        channel.on('data', bytes => {
          if (bytes.equals(Buffer.from('BURST'))) { channel.write(Buffer.alloc(2 * 1024 * 1024, 0x58)); channel.write('BURST-DONE'); }
          else channel.write(bytes);
        });
      });
      session.on('sftp', accept => sftpServer(accept()));
    });
  });
  client.on('error', error => { if (!['ECONNRESET', 'EPIPE'].includes(error.code) && !/before handshake|Unexpected packet/.test(error.message)) console.error(error.message); });
  client.on('close', () => { --stats.active; record(); });
});
server.on('error', error => { console.error(error); process.exit(1); });
server.listen(0, '127.0.0.1', () => console.log(JSON.stringify({ port: server.address().port })));
process.on('SIGTERM', () => server.close(() => process.exit(0)));
