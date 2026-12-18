# Atomic Save and Replace

Saving is a compound correctness operation involving content, replacement, ACLs, streams, backups, locks, and recovery.

<ArchifyDiagram name="atomic-save" />

**Metadata rule.** ACLs and alternate streams are part of the file operation. A successful primary-stream write alone does not establish save correctness.

**Lock rule.** Sharing and editor locks are observed rather than bypassed. Failure leaves a defined recovery path and an actionable error.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
