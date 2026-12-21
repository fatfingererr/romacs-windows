# Bounded Stack Growth

Reader and compiler recursion use an explicit stack-growth mechanism with limits and failure behavior under the Windows native stack budget.

<ArchifyDiagram name="porting-runtime-stack-growth" />

**Not a fixed-size workaround.** Merely selecting a larger initial stack does not define behavior for arbitrary nesting.

**Not unbounded growth.** A resource limit and a Lisp-visible failure path are part of the contract.

**Verification shape.** Deeply nested valid input, invalid input, limit exhaustion, and cleanup exercise both growth and return paths.

**In depth.** [Lisp Nesting Depth](/porting/lisp-depth/) records the full study: every path that spends native stack, GNU Emacs and Neomacs compared mechanism by mechanism and by measurement, and the count-and-grow design that makes the answer the same on every thread and build.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
