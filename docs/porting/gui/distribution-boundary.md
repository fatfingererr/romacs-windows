# Distribution Boundary

An executable, an integrated editor, and a distributable package are different deliverables with different verification requirements.

<ArchifyDiagram name="porting-gui-distribution-boundary" />

**Package contract.** Requirements, file layout, native dependencies, and launch behavior are explicit.

**Verification contract.** Artifact checksums and signatures bind the distributed bytes to a release and signing identity.

**Scope rule.** GUI behavior does not prove worker, live-image, keeper, remote, browser, or foreign-call capabilities. Each capability has its own contract and source evidence.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
