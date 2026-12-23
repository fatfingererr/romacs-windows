## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| W32-SHELL-MSYS-DIRTRACK | `shell-mode`'s directory query for a `bash.exe` on Windows | GNU on Windows asks `w32-application-type` (`w32proc.c`) whether `bash.exe` is an MSYS program, and if so asks it `command pwd -W` for Windows-style directories | Romacs has no `w32-application-type` yet: `shell-mode` asks only when it is defined, so an MSYS bash gets `dirs`, as any other shell, where `shell-mode` signalled for want of the function | **User-observable:** M-x shell with Git's or MSYS2's bash starts on Windows. **Package-observable:** `shell-dirstack-query` is `"dirs"` for an MSYS bash, so `shell-resync-dirs` reads its Unix-style directories (`/c/...`); directory tracking by `cd` commands is unchanged. `test/romacs/lisp/romacs-windows-shells-tests.el` | <!-- symbols: shell-mode, shell-dirstack-query, w32-application-type -->
