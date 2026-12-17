# Native Processes

Windows processes integrate with Romacs through one completion registry and the existing process, channel, filter, and sentinel model.

```mermaid
flowchart LR
    Lisp[Lisp process API] --> Runtime[Romacs process runtime]
    Runtime --> Registry[IOCP-backed source registry]
    Registry --> Create[CreateProcessW and handle list]
    Create --> Child[Native child and job ownership]
    Child --> Registry
    Registry --> Events[Filter, sentinel, and wait events]
    Events --> Lisp
```

**Reading path.**

1. [Asynchronous Process Runtime](/porting/processes/asynchronous-runtime)
2. [Completion Registry](/porting/processes/completion-registry)
3. [Process Creation](/porting/processes/process-creation)
4. [Process Events](/porting/processes/process-events)
5. [Synchronous Process Calls](/porting/processes/synchronous-process)
6. [Command Execution](/porting/processes/command-execution)
7. [Home-directory Semantics](/porting/processes/home-directory)
8. [Failure and Recovery](/porting/processes/failure-recovery)
9. [Process Capability Boundary](/porting/processes/capability-boundary)

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
