# Verification record

Local runs: 2–3 November 2026, Ubuntu 26.04.1 x86_64, Rust 1.99.1, Git 2.53.0,
OpenSSH 10.2p1, bundled SQLite 3.54.1. All data/keys/tokens used by checks are
disposable. Local tests do not alter production state. The separately authorized droplet
rehearsal is recorded in [the target report](rehearsals/2026-11-03-droplet.md).

## Passed

- `cargo fmt --check`.
- `cargo clippy --all-targets --locked -- -D warnings`.
- `cargo test --locked`: twelve Rust tests, covering strict SSH/ref grammar,
  malicious input, hook-parent traversal permissions, key parsing and native fingerprint parity, RSA minimum size,
  symlink escapes, process deadlines, audit failure/append-only behavior, three
  provisioning recovery phases, export/archive barrier concurrency and honest
  ref-update reconciliation.
- `cargo build --locked` and `cargo build --release --locked`; the optimized
  binary reports `gitsvc 0.1.0` and is approximately 5.1 MiB. No release was
  published. Installation is limited to the authorized rehearsal target.
- `python3 tests/preflight.py`: rejects oversized source objects before creating
  an artifact and verifies an allowed self-contained bundle with native Git.
- `python3 tests/sshd_config.py`: installed `sshd -t`/`-T` validate the packaged
  listener syntax and effective security settings. Only host-key and executable
  paths are replaced with disposable/build paths for this check.
- `python3 tests/integration.py`: actual native Git and a loopback OpenSSH listener
  verify dynamic key lookup/forced dispatch, writer push, annotated tag, reader
  clone and push denial, nonmember denial, duplicate/revoked-key tombstones,
  malformed commands/keys, scoped tokens/private metadata, idempotency conflicts,
  stale row versions, blob/pack/quota limits, ref deletion, disabled users,
  emergency denies, coordinated default branch/maintenance, archive/delete/
  restore, confirmed successful-ref audit and export/import with exact ref parity.
- That same scenario holds an active receive session, sends SIGKILL to the daemon,
  verifies access fails and restart retains the admission barrier, stops the
  listener/workers, performs offline reconciliation and verifies service recovery.
  It separately revokes a key during a stalled receive session and confirms both
  termination and denial of new Git operations over an already authenticated SSH
  control connection. Normal restart and recovery-lock exclusion also pass.
- Empty SHA-256 repositories export/import through the explicit empty manifest;
  unsupported import ref namespaces are rejected. The nonempty branch/tag round
  trip is tested with SHA-1 repositories.
- `unshare -Urmpf --mount-proc python3 tests/storage_failures.py`: private bounded
  tmpfs tests cause real ENOSPC from byte exhaustion and separately from inode
  exhaustion, verify refusal of unsafe work/audit mutations, retain existing
  repository state and recover after capacity is restored. Mount changes occur
  only inside that disposable namespace.
- `cargo audit` using cargo-audit 0.22.2 and the fetched RustSec database: no known
  advisories in the final lockfile. Unneeded SSH private-key/signing features were
  removed rather than adding advisory exceptions. OpenSSH performs authentication;
  the Rust key dependency is used only for parsing/fingerprints.

`mise exec -- bash scripts/check` reproduces formatting, lint, Rust tests, debug
build, source preflight, listener configuration, real Git/SSH and bounded-filesystem checks. Run
`mise exec -- cargo audit` separately to refresh advisory evidence. Rust was
installed through mise on this host; a shell may need `mise exec` because Cargo's
directory is not otherwise in PATH.

## Droplet verification and remaining scope

The separate-UID login chain, socket permissions/peer credentials, hard data
filesystem, real EDQUOT/ENOSPC, contained cgroup OOM, host-key persistence and
clean remount checks have now passed on `git.codepilot.com`. The selected active
`sean-schertell/codepilot-website` source passed import, fresh SSH clone, native
integrity checking and export with exact supported-ref parity on 1 GiB RAM.
See [the detailed record](rehearsals/2026-11-03-droplet.md) and its raw metrics.

The owner excluded `codepilot/zia-mapper`; it must not be reintroduced into the
rehearsal or migration scope. The previous inventory's large-object claim proved
incorrect for that excluded project. Source preparation now measures reachable
object sizes before creating/sending an artifact.

Public port 2222 was subsequently authorized, enabled at boot, and verified from
outside the droplet, including host-identity parity and unauthenticated access
denial. See [the activation record](deployments/2026-11-03-public-activation.md).
The owner-approved personal key subsequently passed signed external SSH login,
restricted-command/root-login rejection and denial of ungranted repository access;
see [the enrollment record](deployments/2026-11-03-personal-key.md). The owner-approved
live `cpgit` copy then passed external clone, exact two-branch parity, default-branch
and integrity checks, a new commit pushed/deleted on a disposable branch, confirmed
ref-update audit and a verified self-contained export. See
[the live import record](deployments/2026-11-03-cpgit-import.md).
Other imports, primary cutover and client-remote changes remain pending.

The selected ongoing Gestalt Haus test copy is also ready. After publishing its
seven original local commits, one documentation fix and a concurrent skill update,
original Kirin/GitLab main and CP Git/test-checkout main match `db221df`. Personal-key
clone, ordinary push/pull, disposable ref creation/deletion, native integrity,
confirmed ref-update audit and the final self-contained export all pass. Original
checkout remotes are preserved. See [the test record](deployments/2026-11-03-gestalt-haus-test.md).

No complete
all-project migration report, nonempty SHA-256 target rehearsal, or Hub adapter has
been delivered. The approved source for this rehearsal was only codepilot-website.
Local tests continue to cover empty SHA-256 portability and ordinary SHA-1 history.

All final local checks pass. The stock deployment template still deliberately
requires an operator-confirmed storage boundary and real volume identity. The
rehearsal installer fills those only after inspecting its verified filesystem.
