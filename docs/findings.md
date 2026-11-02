# Implementation findings

Inspected 2 November 2026. This checkout started empty; the first commit preserves
the supplied implementation plan unchanged. The private origin is
`gitlab.codepilot.com/sean-schertell/cpgit`.

The owner approved Rust, native Git/OpenSSH, SSH-only Git transport, SQLite, and
a Unix-socket management API/CLI. Hub integration remains a separate phase. The owner subsequently approved the
full supplied plan and its proposed defaults; questions are reserved for conflicts,
material problems, and missing information rather than individual plan steps.

## Development environment

- Ubuntu 26.04.1 LTS, x86_64 Linux; Git 2.53.0; OpenSSH 10.2p1.
- Rust was absent. Development uses mise-installed Rust 1.99.1, pinned in the repo.
- 16 logical CPUs, 18 GiB RAM; these are development-host measurements, not a
  deployment allocation. Root filesystem is ext4, roughly 767 GiB free and
  58 million free inodes at inspection.
- `/tmp` is a separate tmpfs with user quotas. Large development-tool builds use
  project-local ignored temporary storage after a cargo-audit install hit EDQUOT.
- Passwordless sudo is unavailable. Unprivileged user namespaces work. Tests must
  use disposable resources and must not change the host SSH service or accounts.
- Python's SQLite is 3.46.1. The application must bundle a SQLite version with the
  WAL-reset fix (3.51.3 or later), rather than link this system copy.
  See <https://sqlite.org/releaselog/3_51_3.html>.

## Boundaries and unresolved deployment inputs

This is local implementation authorization, not deployment or migration approval.
No production machine, repositories, credentials, DNS, or remotes will be changed.
No Hub models have been inspected. No source migration access has been requested.

The development root filesystem is shared. A dedicated bounded volume/project
quota, service OS identities, public hostname/port, and deployment resource budget
have not been selected or verified. Production writes must await that decision.
Application reservations and receive checks cannot substitute for a hard disk
boundary. Numerical limits from the plan remain configurable starting defaults.

The daemon owns SQLite and policy. Management, key lookup, and Git sessions use
separate Unix sockets with peer-UID checks. Worker processes never open SQLite.
The operator CLI talks to the same API; offline changes require exclusive ownership.
No web UI, backup service, deploy keys, or GitLab metadata migration is in scope.
