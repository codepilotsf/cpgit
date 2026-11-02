# Verification record

Local run: 2 November 2026, Ubuntu 26.04.1 x86_64, Rust 1.99.1, Git 2.53.0,
OpenSSH 10.2p1, bundled SQLite 3.54.1. All data/keys/tokens used by checks are
disposable. No production service, account, repository, credential, endpoint or
client remote was changed.

## Passed

- `cargo fmt --check`.
- `cargo clippy --all-targets --locked -- -D warnings`.
- `cargo test --locked`: eleven Rust tests, covering strict SSH/ref grammar,
  malicious input, key parsing and native fingerprint parity, RSA minimum size,
  symlink escapes, process deadlines, audit failure/append-only behavior, three
  provisioning recovery phases, export/archive barrier concurrency and honest
  ref-update reconciliation.
- `cargo build --locked` and `cargo build --release --locked`; the optimized
  binary reports `gitsvc 0.1.0` and is approximately 5.1 MiB. No release was
  published and no binary installed into host system paths.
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
build, listener configuration, real Git/SSH and bounded-filesystem checks. Run
`mise exec -- cargo audit` separately to refresh advisory evidence. Rust was
installed through mise on this host; a shell may need `mise exec` because Cargo's
directory is not otherwise in PATH.

## Not run / next environment needed

- The installed production `gitctl` / `git` / `gitlookup` account boundary, fixed
  `/etc/gitsvc/config.toml` login shell chain and systemd cgroup behavior have not
  been exercised on a deployment host. Local SSH tests are rootless and use the
  host account's existing login shell plus a fixed launcher into the Rust parser.
  They use root-owned `/usr/bin/env` to launch the non-root-owned development
  AuthorizedKeysCommand binary. Production uses the directly installed root-owned
  binary and restricted login shell. No rootless fixture is a substitute for the
  production account-separation acceptance check.
- A dedicated deployment volume/project quota, persistent host keys, resource
  envelope and endpoint have not been provisioned or selected. Real EDQUOT on the
  chosen deployment filesystem and cgroup OOM behavior remain target-host checks.
  The local tmpfs byte/inode tests do not claim to verify those mechanisms.
- No largest-source (about 1.2 GB in the earlier inventory) rehearsal or 66-project
  migration/parity report has run. Current source refs, loose objects, LFS and
  external dependencies still need read-authorized inventory/rehearsal.
- No Hub adapter or Rails UI has been implemented or inspected. This was explicitly
  kept separate from the standalone architecture. No Hub availability assertion
  depends on a mock: the standalone service makes no Hub/Rails calls at all.

There are no failing checks in the recorded final local run. The outstanding
items require an authorized isolated target and, for real-source migration
rehearsal, the intended source scope. The deployment template deliberately refuses
production startup with its unconfirmed storage boundary and missing volume ID.
