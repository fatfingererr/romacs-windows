# Native Runtime

Native runtime design connects Windows identity, security, files, and completion sources to the shared VM. The reading path begins with capabilities and ends with Lisp-level evidence.

```mermaid
flowchart TD
    Security[Sources, endpoints, SID, and ACL] --> Paths[WTF-8 and canonical paths]
    Paths --> Identity[File and user identity]
    Identity --> Save[Replacement, locks, and backups]
    Security --> Sources[Generation-tagged sources]
    Sources --> VM[Native VM evaluation]
    VM --> Stack[Bounded stack growth]
    Stack --> Lisp[Core Lisp compatibility]
```

**Reading path.**

1. [Source and Endpoint Security](/porting/runtime/source-endpoint-security)
2. [Native Semantics](/porting/runtime/native-semantics)
3. [WTF-8 Paths](/porting/runtime/wtf8-paths)
4. [File and User Identity](/porting/runtime/file-user-identity)
5. [Atomic Save and Replace](/porting/runtime/atomic-save)
6. [Editor Locks](/porting/runtime/editor-locks)
7. [Time-zone Semantics](/porting/runtime/timezones)
8. [Native Library Loading](/porting/runtime/native-library-loading)
9. [Source Generations](/porting/runtime/source-generations)
10. [Native VM Evaluation](/porting/runtime/native-vm)
11. [Runtime Parity](/porting/runtime/runtime-parity)
12. [Bounded Stack Growth](/porting/runtime/stack-growth)
13. [Core Lisp Compatibility](/porting/runtime/lisp-compatibility)
14. [Runtime Capability Boundaries](/porting/runtime/capability-boundaries)

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
