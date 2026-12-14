# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `1.1.x` | Yes |
| `1.0.x` | Security fixes backported where applicable |
| `< 1.0.0` | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report security issues privately via **GitHub Security Advisories** on the repository (`Security` tab -> `Report a vulnerability`) or by contacting the maintainer directly via GitHub (`@praveenax`).

When reporting, please include:
- A clear description of the vulnerability and potential impact
- Steps to reproduce (or a minimal proof-of-concept)
- Affected crate/package and version (`zylon-core`, `zylondb`, `zylondb-mcp`, etc.)

We aim to acknowledge reports within **72 hours** and provide a remediation timeline once verified.

## Security Considerations for Deployments

- **MCP Server (`zylondb-mcp`):** Always bind to `127.0.0.1` for local use, require `--token` bearer authentication when exposing over HTTP, and use read-only tokens where agents do not need write access.
- **Encryption at Rest:** When enabling `encryptionKeyHex` (ChaCha20-Poly1305), manage keys via environment variables or an OS secrets store—never commit keys to source control.
