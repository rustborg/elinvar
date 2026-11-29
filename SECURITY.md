# Security Policy

## Scope

Elinvar treats model text, SQL DDL input, and JSON results as untrusted data:

- Reading a model never executes code or reaches the network
  ([AGENTS.md](AGENTS.md) law 11).
- Inline inputs (stdin `-` and `elinvar serve --mcp`) do not load local `.als`
  modules from disk.
- Every solve runs with a finite conflict budget so hostile inputs terminate
  with `unknown` rather than hanging ([AGENTS.md](AGENTS.md) law 22).
- The workspace forbids `unsafe` code (`unsafe_code = "forbid"` in
  [Cargo.toml](Cargo.toml)).

## Reporting a vulnerability

Please do not open a public issue for security vulnerabilities (such as
arbitrary file reads, panics/DoS on untrusted input, or soundness bugs that
silently accept broken designs).

Instead, report vulnerabilities privately via GitHub Security Advisories on
<https://github.com/antimora/elinvar/security/advisories/new>. Include a
minimal reproducer model or CLI/MCP input and the version of Elinvar tested.
