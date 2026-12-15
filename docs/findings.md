# Implementation findings

The original implementation plan is preserved in [the build plan](../git-service-build-plan.md).
Development continues on [GitHub](https://github.com/codepilotsf/cpgit).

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

## Service boundaries

The daemon owns SQLite and policy. Management, key lookup, and Git sessions use
separate Unix sockets with peer-UID checks. Worker processes never open SQLite.
The operator CLI talks to the same API; offline changes require exclusive ownership.
The original standalone scope excluded a web UI and backups. Later owner briefs
authorized the standalone console, offline full-instance recovery and read-only
browsing; see [essentials reconciliation](essentials-review.md). Deploy keys and
GitLab metadata migration remain outside scope.
