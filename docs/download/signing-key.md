# Signing Key and Fingerprints

The public key verifies signatures, while the full primary-key fingerprint establishes that the downloaded key is the intended signing identity.

| Field | Verification role |
| --- | --- |
| Key user ID | Human-readable identity associated with the key |
| Full primary-key fingerprint | Exact key identity used for comparison |
| `romacs-windows.asc` | Public key imported by the verifier |
| Release-specific fingerprint publication | Authoritative value for comparison |

**Fingerprint rules.**

- Compare the complete fingerprint, not a short key ID or a suffix.
- Copy the expected value from the same project's authenticated release channel.
- Ignore whitespace formatting only; every hexadecimal digit must match.
- Treat a different fingerprint as a different key until independently verified.

**Key handling.** The public key belongs in the release and documentation assets. Private key material never belongs in the documentation repository or release downloads.
