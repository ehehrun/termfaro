# Termfaro one-time transfer v1 / v2

Scope: explicitly selected SSH hosts and credentials, once, over a user-selected
private IPv4 LAN interface (v1) or nearby Apple peer-to-peer transport (v2).
No accounts, permanent pairing, automatic sync,
device keys, OTP, app protection settings, or SSH host-trust records.

The desktop renders this URI as a QR code:

`termfaro://transfer?v=1&address=192.168.1.2&port=54321&id=<32 lowercase hex>&publicKey=<base64url without padding>`

Receivers also accept the legacy `termato://transfer` scheme. Version 1 deliberately
retains its original `termato-transfer-v1` transcript below, so both schemes derive
the same authenticated session keys without changing stored records or peer compatibility.

For nearby Mac-to-iPhone/iPad transfer, the desktop advertises a temporary Bonjour
service using Network.framework with peer-to-peer interfaces enabled. It returns
the QR only after both listener readiness and registration under the exact service
name are confirmed:

`termfaro://transfer?v=2&transport=applePeer&id=<32 lowercase hex>&publicKey=<base64url without padding>`

Accept exactly those four unique query keys, only the current `termfaro` scheme,
and the same bounded P-256 public key and session ID validation. There is no IP or
port in this offer. The service is `tf-<id>`, type `_termfaro._tcp`, domain `local.`.
The iOS app starts a peer-enabled browser only after scanning, matches that exact
service, cancels discovery, then connects with peer-to-peer enabled. It does not
show an AirDrop recipient chooser or fall back to LAN on failure. Both apps declare
the Bonjour service and local-network purpose. Nearby Apple devices need Wi-Fi
enabled and local-network authorization, but need not join the same Wi-Fi network.
This is not an internet relay for geographically remote devices.

`id` is 16 fresh random bytes. `publicKey` is the desktop's ephemeral P-256
public key in 65-byte uncompressed SEC1/X9.63 format. The QR contains no shared
secret or business records. Production interface enumeration excludes loopback,
public, unspecified, and multicast addresses. Clients accept private, link-local,
and loopback IPv4 literals (loopback permits local protocol tests), never DNS or
arbitrary URLs. Reject duplicate/unknown URI parameters and invalid versions.

The phone generates its own ephemeral P-256 key. Both derive:

```
base = UTF8("termato-transfer-v1\0") || raw_id || desktop_public || phone_public
key = HKDF-SHA256(ECDH_shared_x, salt=raw_id, info=base, length=32)
digest = SHA256(key || base || UTF8("confirm") || fresh_server_challenge[32])
code = zero_pad_decimal(uint32_be(digest[0:4]) % 1000000, 6)
```

For v2, replace only the transcript prefix with
`UTF8("Termfaro transfer v2\0applePeer\0")`; keep the same raw ID/public-key order,
HKDF, challenge, comparison code and AES-GCM framing. Hello.version is `2` for this
transport. A listener accepts only its selected version; v1 and v2 proofs and
encrypted frames cannot be replayed across transports. Payload.version stays `1`
with all original Host/Credential fields unchanged. `vector-peer.json` is the
independent cross-language v2 vector using the same public test-only keys.

Use platform cryptographic libraries. Check public keys on the curve. Ephemeral
private keys and derived keys stay in memory and never enter the business store.

Each TCP frame is `uint32_be(length) || bytes`. Hello JSON is at most 4096 bytes.
All encrypted frames are `nonce[12] || AES-256-GCM-ciphertext || tag[16]`, using a
fresh CSPRNG nonce each time and AAD `base || UTF8(kind)`. Payload plaintext is
at most 16 MiB minus 28 bytes. No HTTP, TLS exceptions, global cleartext policy
changes, redirects, discovery probes, or runtime servers at application startup.

1. Phone sends UTF-8 JSON `{ "version": 1, "sessionId": "<hex id>", "publicKey": "<base64url phone public>" }`.
2. Phone sends an encrypted empty plaintext with kind `hello`, proving possession
   of its ephemeral private key.
3. After verifying proof and committing to this one authenticated phone, desktop
   generates a fresh 32-byte random challenge. It sends encrypted UTF-8 JSON
   `{ "challenge": "<base64url without padding>" }` with kind `confirm`.
   Phone authenticates this frame before deriving/displaying the six-digit code;
   desktop publishes the same code. The challenge is generated after the phone
   public key is fixed, preventing offline selection of keys to collide with a
   previously observed comparison code. The user compares both and permits sending on
   the desktop. No business payload is sent before that action.
4. Desktop sends encrypted UTF-8 JSON with kind `payload`:

```
{
  "version": 1,
  "hosts": [ /* unchanged original Host records */ ],
  "credentials": [ /* unchanged original Credential records */ ],
  "passwords": { /* original credential id: saved password */ },
  "private_keys": { /* original credential id: saved private-key text */ }
}
```

5. Phone validates the payload and previews the additions and skipped counts.
   It shows host endpoints, usernames, credential names, missing credential
   references, and local file references. Secret values stay hidden. Skip a host
   or credential whose ID already exists in the corresponding local collection,
   including records with differing fields or secrets. Insert new IDs with their
   original fields. If a new host references a retained local credential, show
   that credential in the preview and require explicit confirmation.
6. Phone commits any additions atomically using its own existing device key.
   If all records are skipped, the phone verifies that the preview still matches
   local state and skips the write. Then send an encrypted receipt with kind `receipt`:
   `{ "status": "imported" }`. Cancellation can send `{ "status": "cancelled" }`.
   Desktop reports `imported` only for an authenticated imported receipt. If the
   connection fails after commit, phone reports import success plus a receipt
   warning; it never claims local rollback. A missing receipt is unconfirmed.

The desktop session lasts at most 180 seconds, accepts one authenticated phone,
and closes its listener/socket on expiry, cancellation, receipt, data-directory
context change, application lock, or application exit. Invalid unauthenticated
connection attempts do not trigger credential-store reads. Native receivers only
start camera/network on user action, stop on cancellation, bound frame sizes,
and keep decrypted transfer data only in memory while reviewing.

The same lifetime includes Bonjour preparation and discovery. Native status carries
the existing transfer ID before listener preparation completes, so closing the
desktop dialog cancels a pending registration as well as an active transfer.
Cancel, expiry, directory/provider changes and owner teardown stop the listener,
browser and owned connections. The desktop bounds unauthenticated candidates and
the native peer stream bounds each network read/write to 64 KiB. Only an authenticated
`imported` receipt means the phone committed its import; discovery, connection or
successful local writes alone never mean imported.

The source sends secrets only for explicitly selected credentials from the
currently selected credential provider. File-only private-key references cannot
be exported as stored keys; the source must first import that private key into
its existing credential library. Never read arbitrary `identityFile` paths during
transfer or change their semantics/fields. Bare hosts may retain those references
with an explicit receiver warning. Existing backup/Vault schemas are unchanged.

`vector.json` contains public, deterministic test-only keys and wire examples.
Never use these keys, IDs, or nonces outside tests.
