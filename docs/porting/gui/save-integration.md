# GUI Save Integration

A graphical save command composes the native path, identity, ACL, lock, backup, and replacement capabilities into one editor operation.

<ArchifyDiagram name="porting-gui-save-integration" />

**Success means the whole contract succeeded.** A primary-stream write without required metadata or recovery behavior is not equivalent.

**User-visible failure.** Permission, sharing, lock, and replacement failures remain distinguishable enough to guide recovery.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
