# Synchronous Process Calls

Synchronous APIs such as `call-process` are implemented over the same native process semantics and cleanup rules as asynchronous execution.

<ArchifyDiagram name="porting-processes-synchronous-process" />

**No second backend.** Synchronous waiting does not justify different lookup, inheritance, output, or error semantics.

**Completion rule.** The API returns only after the required process and output semantics complete. Failure to start and nonzero exit remain distinguishable from success.

**Resource rule.** All native handles and child registrations have cleanup paths for normal return and errors.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
