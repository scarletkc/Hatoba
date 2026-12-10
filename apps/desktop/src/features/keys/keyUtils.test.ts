import { describe, expect, it } from "vitest";
import { keyAlgoName, keyTypeLabel } from "./keyUtils";

describe("keyTypeLabel", () => {
  it("names each algorithm, with the size where it varies", () => {
    expect(keyTypeLabel({ algorithm: "ed25519", bits: 256 })).toBe("ED25519");
    expect(keyTypeLabel({ algorithm: "ecdsa", bits: 384 })).toBe("ECDSA P-384");
    expect(keyTypeLabel({ algorithm: "rsa", bits: 4096 })).toBe("RSA 4096");
    expect(keyTypeLabel({ algorithm: "mldsa44_ed25519", bits: 512 })).toBe("MLDSA44-ED25519");
    expect(keyTypeLabel({ algorithm: "mldsa87_p384", bits: 640 })).toBe("MLDSA87-P384");
  });
});

describe("keyAlgoName", () => {
  it("leaves the size out", () => {
    expect(keyAlgoName("ecdsa")).toBe("ECDSA");
    expect(keyAlgoName("rsa")).toBe("RSA");
    expect(keyAlgoName("mldsa44_ed25519")).toBe("MLDSA44-ED25519");
    expect(keyAlgoName("mldsa87_p384")).toBe("MLDSA87-P384");
  });
});
