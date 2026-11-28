# Test fixture: a CA made by rcgen 0.13

Used only by `tests/ca_upgrade.rs`. It proves that a CA persisted by warte 1.6.60 (rcgen 0.13.2) keeps working after the move to rcgen 0.14.

- `ca.pem` is the CA certificate. Its subject is "warte test fixture CA, do not trust", O "Test fixture only".
- `ca-key.test-only.der` is its key. **It was generated only for this fixture, has never been a deployed CA, and no deployment trusts it.**
- `agent-013.pem` is an agent certificate that the rcgen 0.13 code issued from this CA.

The files were made once by warte 1.6.60's `CertificateAuthority`, with only the CA's name changed to the fixture name above.
