# Completion Registry

A process-level I/O completion port registry owns native registrations and converts completions into generation-checked Romacs events.

<ArchifyDiagram name="porting-processes-completion-registry" />

**Registry responsibilities** include registration lifetime, completion routing, cancellation, EOF, stale-source rejection, and cleanup.

**One registry.** Processes and compatible local sockets share the same completion model rather than introducing separate polling loops.

---

<small>See more: [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
