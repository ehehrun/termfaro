// Independent Node crypto/TCP peer for the shared, deterministic test-only vector.
const fs = require('node:fs');
const net = require('node:net');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const vector = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const mode = process.argv[3];
const server = net.createServer(socket => {
  let buffered = Buffer.alloc(0), phase = 0, key, base;
  const frame = value => { const prefix = Buffer.alloc(4); prefix.writeUInt32BE(value.length); socket.write(Buffer.concat([prefix, value])); };
  const open = (kind, value) => { const decipher = crypto.createDecipheriv('aes-256-gcm', key, value.subarray(0, 12)); decipher.setAAD(Buffer.concat([base, Buffer.from(kind)])); decipher.setAuthTag(value.subarray(-16)); return Buffer.concat([decipher.update(value.subarray(12, -16)), decipher.final()]); };
  socket.on('data', bytes => {
    buffered = Buffer.concat([buffered, bytes]);
    while (buffered.length >= 4 && buffered.length >= 4 + buffered.readUInt32BE()) {
      const value = buffered.subarray(4, 4 + buffered.readUInt32BE()); buffered = buffered.subarray(4 + buffered.readUInt32BE());
      if (phase++ === 0) {
        const hello = JSON.parse(value); assert.equal(hello.version, 1); assert.equal(hello.sessionId, vector.sessionId);
        const phone = Buffer.from(hello.publicKey, 'base64url'); const desktop = Buffer.from(vector.serverPublicKey, 'base64url');
        const ecdh = crypto.createECDH('prime256v1'); ecdh.setPrivateKey(Buffer.from(vector.serverPrivateKeyHex, 'hex'));
        base = Buffer.concat([Buffer.from('termato-transfer-v1\0'), Buffer.from(vector.sessionId, 'hex'), desktop, phone]);
        key = Buffer.from(crypto.hkdfSync('sha256', ecdh.computeSecret(phone), Buffer.from(vector.sessionId, 'hex'), base, 32));
      } else if (phase === 2) {
        assert.equal(open('hello', value).length, 0);
        const challenge = crypto.randomBytes(32);
        const digest = crypto.createHash('sha256').update(Buffer.concat([key, base, Buffer.from('confirm'), challenge])).digest();
        console.log('code:' + String(digest.readUInt32BE() % 1000000).padStart(6, '0'));
        const confirmationNonce = crypto.randomBytes(12), confirmationCipher = crypto.createCipheriv('aes-256-gcm', key, confirmationNonce);
        confirmationCipher.setAAD(Buffer.concat([base, Buffer.from('confirm')]));
        const confirmation = Buffer.concat([confirmationNonce, confirmationCipher.update(JSON.stringify({challenge:challenge.toString('base64url')})), confirmationCipher.final(), confirmationCipher.getAuthTag()]);
        if (mode === 'confirm-tamper') confirmation[confirmation.length - 1] ^= 1;
        frame(confirmation);
        if (mode === 'confirm-tamper') continue;
        if (mode === 'cancel') continue;
        if (mode === 'oversize') { const prefix = Buffer.alloc(4); prefix.writeUInt32BE(16 * 1024 * 1024 + 1); socket.write(prefix); continue; }
        const nonce = crypto.randomBytes(12); const cipher = crypto.createCipheriv('aes-256-gcm', key, nonce); cipher.setAAD(Buffer.concat([base, Buffer.from('payload')]));
        const payload = Buffer.concat([nonce, cipher.update(vector.plaintext), cipher.final(), cipher.getAuthTag()]);
        if (mode === 'tamper') payload[payload.length - 1] ^= 1;
        frame(payload);
        if (mode === 'receipt-fail') setTimeout(() => socket.resetAndDestroy(), 30);
      } else {
        assert.deepEqual(JSON.parse(open('receipt', value)), { status: 'imported' });
        console.log('imported'); socket.end();
      }
    }
  });
  socket.on('error', error => { if (error.code !== 'ECONNRESET') throw error; });
});
server.listen(0, '127.0.0.1', () => console.log(server.address().port));
