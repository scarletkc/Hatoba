import type { KeyView } from "@/ipc/types";

const ALGORITHM_NAMES: Record<KeyView["algorithm"], string> = {
  ed25519: "ED25519",
  ecdsa: "ECDSA",
  rsa: "RSA",
  mldsa44_ed25519: "MLDSA44-ED25519",
  mldsa87_p384: "MLDSA87-P384",
};

export function keyTypeLabel(k: Pick<KeyView, "algorithm" | "bits">): string {
  switch (k.algorithm) {
    case "rsa":
      return `RSA ${k.bits}`;
    case "ecdsa":
      return `ECDSA P-${k.bits}`;
    default:
      return keyAlgoName(k.algorithm);
  }
}

export function keyAlgoName(algorithm: KeyView["algorithm"]): string {
  return ALGORITHM_NAMES[algorithm];
}

const HOST_KEY_TYPES: Record<string, string> = {
  "ssh-ed25519": "ED25519",
  "ssh-ed448": "ED448",
  "ssh-rsa": "RSA",
  "ecdsa-sha2-nistp256": "ECDSA P-256",
  "ecdsa-sha2-nistp384": "ECDSA P-384",
  "ecdsa-sha2-nistp521": "ECDSA P-521",
};

/** A server's key type as the keys list names its own types; a type it doesn't know keeps its SSH name. */
export function hostKeyTypeLabel(keyType: string): string {
  return HOST_KEY_TYPES[keyType] ?? keyType;
}

export function shortFingerprint(fp: string): string {
  const colon = fp.indexOf(":");
  const body = fp.slice(colon + 1);
  if (body.length <= 18) return fp;
  return `${fp.slice(0, colon + 1)}${body.slice(0, 10)}…${body.slice(-6)}`;
}
