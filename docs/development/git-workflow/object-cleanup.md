# Safe Object Cleanup

Configuration restricts future downloads but does not remove objects already present. A verified fresh-clone replacement is safer than aggressive pruning in a valuable checkout.

```mermaid
flowchart TD
    Work[Check for uncommitted work] --> Backup[Preserve work outside disposable clone]
    Backup --> Fresh[Create fresh docs-only clone]
    Fresh --> Hash[Compare commit and tree hashes]
    Hash --> Content[Verify diffs and required files]
    Content --> Swap[Replace only after verification]
    Swap --> Remove[Remove old object store]
    Remove --> Verify[Verify status, refspec, filter, and size]
```

**Safety rules.**

- Never prune a checkout containing work that has not been preserved.
- Compare the old and new commit and tree before deleting anything.
- Keep the old object store as a temporary backup until replacement verification succeeds.
- Do not use aggressive garbage collection to repair a partial clone with intentionally absent promised objects.
- Reject the replacement if content differs or the expected branch is absent.

A disposable checkout can simply be deleted and cloned again after uncommitted work is saved elsewhere.
