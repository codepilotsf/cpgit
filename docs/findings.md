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

## Initial boundaries and subsequent target authorization

The initial build authorized local implementation, not deployment or migration.
The owner subsequently provided the new `git.codepilot.com` droplet for rehearsal
and directed work to continue on its existing 1 GiB RAM. Root SSH access works.
Distinct identities, a physically reserved bounded filesystem, real resource
failures and the approved active-source round trip have now been tested there.
See [the dated target record](rehearsals/2026-11-03-droplet.md) for exact results,
limits, fixes and remaining activation scope.

The approved source is `sean-schertell/codepilot-website`. The owner explicitly
excluded the dead `codepilot/zia-mapper` project after fresh inspection contradicted
its older object-size inventory. It must not be treated as a target sizing or
migration requirement. No original GitLab data was changed.

The owner subsequently authorized public port 2222; it is externally verified and
enabled at boot. See [the activation record](deployments/2026-11-03-public-activation.md).
The owner then approved their existing GitLab key for personal access; see the
[enrollment record](deployments/2026-11-03-personal-key.md). The owner then selected
`cpgit` as the first live copy; [import and external verification](deployments/2026-11-03-cpgit-import.md)
are complete with personal repository-admin access. Other imports, primary cutover
and client-remote changes still await direction.
No Hub models have been inspected.
Numerical defaults remain configurable; the tested VM budget is established by
measurement, not by the earlier proposed 2 GiB budget.

The daemon owns SQLite and policy. Management, key lookup, and Git sessions use
separate Unix sockets with peer-UID checks. Worker processes never open SQLite.
The operator CLI talks to the same API; offline changes require exclusive ownership.
The original standalone scope excluded a web UI and backups. Later owner briefs
authorized the standalone console, offline full-instance recovery and read-only
browsing; see [essentials reconciliation](essentials-review.md). Deploy keys and
GitLab metadata migration remain outside scope.
