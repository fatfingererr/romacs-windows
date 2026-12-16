# Distribution Boundary

An executable, an integrated editor, and a distributable package are different deliverables with different verification requirements.

```mermaid
flowchart LR
    Binary[Native executable] --> Integration[Integrated editor behavior]
    Integration --> Package[Installer or portable archive]
    Package --> Checksum[Checksum manifest]
    Checksum --> Signature[Detached signature]
    Signature --> Release[Immutable release artifact]
```

**Package contract.** Requirements, file layout, native dependencies, and launch behavior are explicit.

**Verification contract.** Artifact checksums and signatures bind the distributed bytes to a release and signing identity.

**Scope rule.** GUI behavior does not prove worker, live-image, keeper, remote, browser, or foreign-call capabilities. Each capability has its own contract and source evidence.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
