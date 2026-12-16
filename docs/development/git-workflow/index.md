# Docs-only Git Workflow

The remote contains a full Romacs source tree and an independent documentation branch. A documentation checkout selects only `docs/windows` so ordinary fetch and pull operations do not collect source branches.

```mermaid
flowchart LR
    Remote[GitHub repository] -->|single-branch refspec| Docs[docs/windows checkout]
    Remote -. not fetched .-> Source[Source branches]
    Remote -. tag auto-follow disabled .-> Tags[Source tags]
    Docs --> Filter[blob:none partial clone]
    Filter --> Small[Small documentation object store]
    Source --> Separate[Separate source checkout]
```

**Reading path.**

1. [Fresh Docs-only Clone](/development/git-workflow/fresh-clone)
2. [Existing Checkout Configuration](/development/git-workflow/existing-checkout)
3. [Verify the Configuration](/development/git-workflow/verify)
4. [Fetch Safety Rules](/development/git-workflow/fetch-rules)
5. [Separate Source Checkout](/development/git-workflow/source-checkout)
6. [Safe Object Cleanup](/development/git-workflow/object-cleanup)

**Central rule.** Branch selection is the primary safeguard. Partial clone limits file blobs; it does not make a wildcard branch fetch equivalent to a docs-only fetch.
