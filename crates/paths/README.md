# paranoid-paths

What a name in an archive leads to: whether it is fit to unpack to, the path that is left of it, and when two names are one.
`paranoid-zip` and `paranoid-tar` use it. It has no dependencies and touches no disk.

## Decisions

- **One place for it.** Where names lead is what most faults of unpackers are about; two copies would come to differ.
- **Both slashes part folders when it is asked whether a name leads outside**, whatever system it is for: what is refused on one
  is refused on all.
- **A path is refused, and never mended, if it leads outside**: `../a` does not become `a`. Parts that are empty or `.` are left
  out, as they lead nowhere, and a drive behind them (`./C:x`) is seen.
- **Names that differ only in capitals of ASCII are one.** Other capitals, and accents that may be written in two ways, are not
  looked at: for that a caller needs `paranoid-unicode`.
- Names that Windows keeps for devices (`CON`, `NUL`) are not looked for.
