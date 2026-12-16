# Editor — Task 011

Task 011 connects the native VM to a real Windows graphical host and validates an end-to-end developer preview. It is a significant integration milestone, but it is not a release announcement.

## Goal

- Open a native window and render Romacs frames through the existing display architecture.
- Accept native keyboard, composition, clipboard, and pointer input.
- Use Windows fonts and file semantics without creating a second editor model.
- Exercise editing and saving as an integrated application rather than isolated primitives.

## Compatibility design

### Window and GPU host

- Use `winit` for the native window and host event stream.
- Use `wgpu` with Vulkan for drawing on the display runtime's render thread.
- Translate host events into shared VM and display contracts.
- Preserve immutable frame snapshots; the renderer does not acquire editor-state ownership.

### Fonts and text input

- Discover fonts from Windows font locations.
- Provide CJK fallback through the existing font and layout boundaries.
- Route Microsoft IME composition through the host rather than reducing composition to plain key events.
- Preserve the distinction between composition, committed text, and commands.

### Clipboard and pointer input

- Integrate native clipboard input and mouse events at the host boundary.
- Convert them into the same command and editor-state paths used by Romacs rather than implementing Windows-only buffer mutation.

### File saving

- Build on the native path, identity, ACL, locking, backup, and replacement capabilities established in Task 007.
- Report sharing, permission, and lock failures honestly.
- Do not treat a successful primary-stream write as proof that every file-preservation requirement succeeded.

## Rejected shortcuts

- A terminal frontend or a separate Windows-specific editor core.
- Rendering that reads or mutates live Lisp objects directly.
- A synthetic input path that bypasses normal VM commands.
- Ignoring IME composition, CJK fallback, ACLs, locks, or backup behavior to obtain a visually plausible demo.

## Validation

The recorded round validates a **GUI developer preview**, including native window creation, GPU presentation, text and input integration, and editing workflows.

The preview demonstrates integration; it does not turn all upstream capabilities into supported Windows features. In particular:

- it does not establish worker isolate or live-image support;
- it does not complete keeper, remote, browser, or every local-service transport;
- it does not replace broader GUI regression, packaging, signing, installer, and release qualification;
- it does not by itself validate the full direct C foreign-call suite.

## Status

**Validated developer preview; not a published release.** Release artifacts and verification instructions belong on the [Download](/download) page and must only describe artifacts that actually exist.

The process and agent rounds build on this host in [Processes and Hardening](/porting/processes) and [Agents and Local Services](/porting/agents).
