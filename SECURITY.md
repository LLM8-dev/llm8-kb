# Security Policy

## Reporting a vulnerability

Report vulnerabilities privately to the maintainers. Do not open a
public issue for a suspected vulnerability.

## Posture

- **No network surface**: this repository is a library/CLI for local
  training and knowledge tooling; it ships no service endpoint.
- **Local artifacts stay local**: corpora, model checkpoints, and the
  knowledge-graph SQLite database are untracked build artifacts.
- **No credentials**: training runs read only local files; nothing here
  stores, forwards, or prints secrets.
- **Scratch work only under the system temp directory**: generated code
  checks run in `/tmp`, never inside the repository.
