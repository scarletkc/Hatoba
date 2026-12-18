#!/usr/bin/env bash
# Regenerates the TEST-ONLY key fixtures in keys/. None of these keys protect anything.
# Requires: ssh-keygen (OpenSSH 9.x), openssl, puttygen (>= 0.78 for ppk v3).
# Passphrase of every encrypted fixture: hatoba-test
set -euo pipefail
cd "$(dirname "$0")"
rm -rf keys && mkdir keys && cd keys
PASS=hatoba-test
echo -n "$PASS" > pass.txt

# OpenSSH format
ssh-keygen -q -t ed25519 -N '' -C 'test-ed25519' -f ed25519
ssh-keygen -q -t ed25519 -N "$PASS" -C 'test-ed25519-enc' -f ed25519_enc
ssh-keygen -q -t rsa -b 2048 -N '' -C 'test-rsa' -f rsa
ssh-keygen -q -t rsa -b 2048 -N "$PASS" -C 'test-rsa-enc' -f rsa_enc
ssh-keygen -q -t ecdsa -b 256 -N '' -C 'test-ecdsa256' -f ecdsa256
ssh-keygen -q -t ecdsa -b 384 -N '' -C 'test-ecdsa384' -f ecdsa384
ssh-keygen -q -t ecdsa -b 521 -N '' -C 'test-ecdsa521' -f ecdsa521
ssh-keygen -q -t ecdsa -b 256 -N "$PASS" -C 'test-ecdsa256-enc' -f ecdsa256_enc

# PEM: PKCS#1 RSA, SEC1 EC, PKCS#8 (plain and encrypted)
ssh-keygen -q -t rsa -b 2048 -m PEM -N '' -C pem -f rsa_pkcs1
ssh-keygen -q -t rsa -b 2048 -m PEM -N "$PASS" -C pem -f rsa_pkcs1_enc
ssh-keygen -q -t ecdsa -b 256 -m PEM -N '' -C pem -f ec_sec1
ssh-keygen -q -t ecdsa -b 256 -m PEM -N "$PASS" -C pem -f ec_sec1_enc
# ssh-keygen ignores -m PKCS8 for ed25519, so use openssl for real PKCS#8 ed25519 keys
openssl genpkey -algorithm ed25519 -out ed25519_pkcs8 2>/dev/null
# ssh-keygen cannot read PKCS#8 ed25519, so build the .pub line from the raw public key
openssl pkey -in ed25519_pkcs8 -pubout -outform DER 2>/dev/null | tail -c 32 | python3 -c '
import base64, struct, sys
raw = sys.stdin.buffer.read()
blob = struct.pack(">I", 11) + b"ssh-ed25519" + struct.pack(">I", len(raw)) + raw
print("ssh-ed25519", base64.b64encode(blob).decode(), "pkcs8")' > ed25519_pkcs8.pub
ssh-keygen -q -t rsa -b 2048 -m PKCS8 -N '' -C pem -f rsa_pkcs8
ssh-keygen -q -t ecdsa -b 256 -m PKCS8 -N '' -C pem -f ec_pkcs8
openssl pkcs8 -topk8 -v2 aes-256-cbc -in ed25519_pkcs8 -passout pass:"$PASS" -out ed25519_pkcs8_enc 2>/dev/null
cp ed25519_pkcs8.pub ed25519_pkcs8_enc.pub
ssh-keygen -q -t rsa -b 2048 -m PKCS8 -N "$PASS" -C pem -f rsa_pkcs8_enc
# Legacy encrypted PEM with AES-256-CBC (ssh-keygen only writes AES-128)
openssl rsa -in rsa_pkcs1 -aes256 -traditional -passout pass:"$PASS" -out rsa_pkcs1_aes256 2>/dev/null

# Security key (FIDO) key files. ssh-keygen needs a security key to make one, so write them with a
# made-up key handle and the public keys above. Re-encrypting one needs no security key.
python3 - <<'PY'
import base64, struct

def s(b):
    return struct.pack(">I", len(b)) + b

def public_parts(path):
    blob, parts = base64.b64decode(open(path).read().split()[1]), []
    while blob:
        n = struct.unpack(">I", blob[:4])[0]
        parts.append(blob[4:4 + n])
        blob = blob[4 + n:]
    return parts[1:]

def write(path, algorithm, public):
    public = s(algorithm) + b"".join(map(s, public)) + s(b"ssh:")
    flags = b"\x01"  # A touch is required.
    private = b"\0" * 8 + public + flags + s(b"\x2a" * 64) + s(b"") + s(b"test-" + path.encode())
    private += bytes(range(1, -len(private) % 8 + 1))
    key = b"openssh-key-v1\0" + s(b"none") + s(b"none") + s(b"") + struct.pack(">I", 1)
    text = base64.b64encode(key + s(public) + s(private)).decode()
    lines = [text[i:i + 70] for i in range(0, len(text), 70)]
    with open(path, "w", newline="\n") as f:
        f.write("\n".join(["-----BEGIN OPENSSH PRIVATE KEY-----", *lines, "-----END OPENSSH PRIVATE KEY-----", ""]))

write("ed25519_sk", b"sk-ssh-ed25519@openssh.com", public_parts("ed25519.pub"))
write("ecdsa256_sk", b"sk-ecdsa-sha2-nistp256@openssh.com", public_parts("ecdsa256.pub"))
PY
chmod 600 ed25519_sk ecdsa256_sk
cp ed25519_sk ed25519_sk_enc
ssh-keygen -q -p -P '' -N "$PASS" -f ed25519_sk_enc >/dev/null

# PuTTY: v2 and v3, plain and encrypted, converted from the OpenSSH keys above
for v in 2 3; do
  puttygen ed25519 -O private -o ed25519_v$v.ppk --ppk-param version=$v
  puttygen ed25519 -O private -o ed25519_v${v}_enc.ppk --ppk-param version=$v --new-passphrase pass.txt
  puttygen rsa -O private -o rsa_v$v.ppk --ppk-param version=$v
  puttygen rsa -O private -o rsa_v${v}_enc.ppk --ppk-param version=$v --new-passphrase pass.txt
  puttygen ecdsa256 -O private -o ecdsa256_v$v.ppk --ppk-param version=$v
  puttygen ecdsa384 -O private -o ecdsa384_v$v.ppk --ppk-param version=$v
  puttygen ecdsa521 -O private -o ecdsa521_v$v.ppk --ppk-param version=$v
  puttygen ecdsa256 -O private -o ecdsa256_v${v}_enc.ppk --ppk-param version=$v --new-passphrase pass.txt
done

# Expected fingerprints ("<key name> <SHA256:...>"), straight from OpenSSH
for f in *.pub; do echo "${f%.pub} $(ssh-keygen -l -E sha256 -f "$f" | awk '{print $2}')"; done > fingerprints.txt
