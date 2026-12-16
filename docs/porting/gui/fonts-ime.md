# Fonts and IME

Windows font discovery, CJK fallback, and Microsoft IME composition enter through the font and host boundaries rather than being reduced to plain keystrokes.

```mermaid
flowchart LR
    Fonts[Windows font folders] --> Discovery[Font discovery]
    Discovery --> Fallback[CJK fallback]
    Fallback --> Layout[Shaping and layout]
    IME[IME composition events] --> Host[Host composition state]
    Host --> Commit[Committed text or command]
    Commit --> Layout
```

**Font contract.** Discovery, metrics, shaping, and fallback remain presentation concerns. The evaluator does not search font folders.

**IME contract.** Composition, committed text, and commands are distinct states. Composition updates do not bypass the ordinary text-insertion and display contracts.

**Verification shape.** Mixed Latin and CJK text, fallback selection, composition update, commit, cancellation, and caret presentation exercise the complete path.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
