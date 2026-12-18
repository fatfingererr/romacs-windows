# WTF-8 Path Representation

WTF-8 carries Windows path text across Rust and Lisp boundaries without assuming every native path is valid UTF-8.

<ArchifyDiagram name="porting-runtime-wtf8-paths" />

**Boundary rule.** Conversion occurs at explicit host interfaces. Arbitrary text is not treated as a path merely because it uses the same string type.

**Lossless conversion rule.** Native path data is not replaced with a lossy character for convenience. Invalid path input fails at the boundary rather than addressing a different file.

**Relationship to canonical paths.** WTF-8 preserves representation; canonical decoding and path normalization preserve identity. Both are required, and neither substitutes for the other.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
