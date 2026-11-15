# Verification record

The latest owner-authorized target upgrade is recorded in
[the 4 November deployment report](deployments/2026-11-04-friendly-urls.md).
Preparation-only statements below describe the earlier candidates.

Local runs: 2–3 November 2026, Ubuntu 26.04.1 x86_64, Rust 1.99.1, Git 2.53.0,
OpenSSH 10.2p1, bundled SQLite 3.54.1. All data/keys/tokens used by checks are
disposable. Local tests do not alter production state. The separately authorized droplet
rehearsal is recorded in [the target report](rehearsals/2026-11-03-droplet.md).

## Passed

- `cargo fmt --check`.
- `cargo clippy --all-targets --locked -- -D warnings`.
- `cargo test --locked`: thirteen Rust tests, covering strict SSH/ref grammar,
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
all-project migration report or nonempty SHA-256 target rehearsal has been
delivered. The approved source for this rehearsal was only codepilot-website.
Local tests continue to cover empty SHA-256 portability and ordinary SHA-1 history.

All final local checks pass. The stock deployment template still deliberately
requires an operator-confirmed storage boundary and real volume identity. The
rehearsal installer fills those only after inspecting its verified filesystem.

## Friendly clone URLs and shared SSH preparation

`mise exec -- bash scripts/check` passes for this change, including formatting,
Clippy, thirteen Rust tests, the debug build, source preflight, OpenSSH config,
real Git/SSH integration, and both rootless byte/inode ENOSPC scenarios.
Dependencies are unchanged, so the earlier advisory audit evidence is retained.

The disposable integration uses the packaged shared-listener Git rules with test
account/path substitutions. Named-route push/clone and SSH shorthand pass;
legacy UUID routes return the same refs. Reader/nonmember denial, revocation,
archive/delete/restore and confirmed ref audits use the current UUID policy after
name resolution. Metadata omits port 22 and retains a configured nondefault port.
Invalid, conflicting and deleted clone-name reservations are rejected. Display
renames retain the URL, and imports can select a distinct clone name.

The migration test starts from a version-1 policy store with colliding active and
deleted names. An injected audit failure leaves no partial route table or version
advance; retry assigns deterministic unique names, preserves the native repository
identity and does not reassign names or repeat migration audits on reopening.
Database triggers reject changing or deleting a reserved route.

Native `sshd -t`/`-T` validate both packaged configurations. The shared-listener
fixture compares the entire effective administrative configuration before/after
and confirms Git's public-key-only policy and disabled PTY/forwarding. Real SSH
integration runs on an unprivileged ephemeral port, with the existing rootless
login-launcher substitution. It does not establish port-22 target acceptance.

During this preparation run, the activated droplet, live policy/binary, listener
configuration, host keys and client remotes were not changed. Separate-UID shared-listener login, actual admin
access, host-key handling, PAM/session cgroups, combined worker/daemon resource
limits and external port-22 clone/push remain target deployment checks described
in [operations](operations.md#shared-ssh-on-port-22). Earlier dedicated-listener
target evidence does not cover those new boundaries.

## Editable clone names and Hub actor context

The follow-up owner direction retires a previous named route on explicit rename.
Schema 3 preserves each name's ownership while selecting one active route.
Current repository admins can rename with an expected version; display-only
changes keep the route. The required `mise exec -- bash scripts/check` passes
for the final candidate, including a real native SSH rename, denial of the retired
route, preserved UUID access, collision/stale-edit rejection and both storage
exhaustion scenarios. The optimized release build also passes.

The native integration covers privileged bridge edits on behalf of a regular
repository admin. Writer, disabled-user and emergency-denied actors are refused
inside the mutation transaction; a regular repository admin cannot use the
service-admin-only delegation field. Success uses the selected actor in audit.
The existing permission and lifecycle scenarios still pass after route retirement.

Hub integration work now exists in its separate repository. At this record's
creation the Git binary, bridge and shared port-22 candidate remain unapplied on
the live target. A read-only native `sshd -t`/`-T` comparison of the proposed
Git-only Match rules against the actual target configuration passes and preserves
every effective root and cpgit-bridge setting. This is configuration evidence,
not deployment or shared-worker-cgroup acceptance.

## Live named URLs and Hub deployment, 4 November 2026

The owner subsequently authorized deployment. The Git binary/bridge and Hub are
now deployed; schema 3 assigns readable URLs to all three active repositories.
External port-22 named reads and legacy port-2222 UUID reads return the original
refs for each. A fresh Gestalt Haus clone, strict native integrity check and a
disposable branch push/deletion pass with actual confirmed ref-update audits.
Final direct ref maps match the pre-upgrade maps, including the retained cpgit
snapshot. No existing checkout remote was changed.

The deployed Hub container's real bridge inventory contains the canonical URLs.
Its repository editor successfully renamed Gestalt Haus to a temporary named
route; external SSH accepted it and rejected the previous name. A second editor
request restored `gestalt-haus-test`, after which that address worked and the
temporary name was retired. Both edits used fresh versions and generated
completed repository-update audits. The metadata migration is present, and the
new release passes public HTTPS `/up`. No production login/OTP was created for
browser testing; browser coverage is the local authenticated journey recorded in
the deployment report.

Fresh Git-host administrative SSH works. Native SSH config validation and full
effective root/bridge policy comparison pass. Shared-listener command, PTY,
SFTP, forwarding and unenrolled-key denials pass. A real Git worker enters the
bounded UID session scope, the parent memory/CPU/task ceilings are observed,
logout preserves daemon readiness, and filesystem separation checks pass.
Units are active/enabled with persistent configuration. A reboot, live resource
exhaustion/failure injection and new live reader/revocation/lifecycle scenarios
were not performed. Those permission/lifecycle cases remain covered by the final
disposable integration suite; earlier dedicated-listener target evidence is
separate. See the [deployment report](deployments/2026-11-04-friendly-urls.md)
and its machine-readable evidence for exact versions, limits and audit IDs.

## Permanent repository purge, 13 November 2026

Schema 4 adds the `purged` lifecycle and `purged_at` tombstone via a foreign-key
checked table rebuild. The service-admin `POST /v1/repositories/ID/purge` contract
requires the expected version, a stable idempotency key, and the exact current
display name; unknown fields, stale versions, wrong names, non-service-admin
callers, and repeat purges are rejected before the durable intent.

The final candidate's `mise exec -- bash scripts/check` passed formatting,
Clippy, the debug build, source preflight, both OpenSSH configuration checks, and
the real Git/SSH integration. Rust coverage is twenty-one tests: the existing
eight policy, five recovery, and eight purge tests. The purge tests cover a held
session and queued sibling job, actual canonical/export/staging/consumed-upload
byte removal, the retained UUID/name/route/audit tombstone, denied admission and
name reuse, restart after partial removal, symlink and hard-link refusal with
explicit retry, a sibling archive success and a sibling `set-head` failure that
must both leave the purge barrier in place, completion below a deliberately
impossible free-space floor, and denial of residual export downloads after a
failed purge and restart. The integration scenario adds service-admin-only
access, missing/mismatched stale versions, unknown fields, exact-name rejection,
idempotent replay with a changed body, the `already_purged` code, purged-listing
exclusion, byte/artifact removal, and permanent denial of SSH, restore, exports,
metadata edits, maintenance, membership replacement and clone-name reuse. A queued
storage-parked export is cancelled by purge, cannot be retried offline behind its
fence, and no longer prevents physical removal; pending-purge membership changes
are also refused. It also
fails a purge with a symlinked staging artifact, proves the residual export
download returns `404` both before and after a restart, and completes the
already-authorized purge with offline retry after the fault is removed.

The last `scripts/check` step, `unshare -Urmpf --mount-proc python3
tests/storage_failures.py`, still cannot run on this host: AppArmor restricts
unprivileged user namespaces (`kernel.apparmor_restrict_unprivileged_userns=1`;
`unshare -Ur` fails writing `uid_map`). This is an environment limitation, not a
purge-code result. As a bounded substitute, the lead ran the same script in an
isolated local Docker container (no network, repository mounted read-only,
`/usr`, `/lib` and `/lib64` read-only, a 128 MiB tmpfs `/tmp`, 384 MiB memory,
one CPU, 128 pids, `SYS_ADMIN` added, AppArmor unconfined) and recorded real
ENOSPC byte and inode exhaustion passes in
`/tmp/cpgit-purge-storage-container.log`. Host security settings were not
changed; the canonical namespace step still needs a host that permits it. This
worker did not independently re-run that container substitute. Dependencies are
unchanged, so the previous `cargo audit` evidence is retained. No target host,
production data, service, listener or remote was touched.


## Standalone browser management candidate, 15 November 2026

`mise exec -- bash scripts/check` passes for the local web candidate, including
formatting, Clippy, thirty Rust tests, native Git/OpenSSH integration, the new
HTTP/SMTP browser integration, three read-only installer guard tests, and real
rootless byte and inode ENOSPC recovery. No disposable target installer or
rehearsal was run against the activated service.

The browser integration exercises emailed OTP and replay rejection, strict
Host/Origin/CSRF checks, role visibility and denied operations, escaped content,
stale edits, idempotent actions, native key revocation, interrupted/resumed bounded
uploads, native bundle import/export with exact supported refs and checksum parity,
retained-data lifecycle and current-policy session invalidation. Rust tests add
OTP expiry/guess/delivery/audit failure, hashed secrets, wrong peer UID, blocked
impersonation/operator tokens and transactional schema-5 migration failure.

The rendered UI was inspected at 1440px desktop and 390px mobile widths with
synthetic local identities/repositories. Real browser form submission exposed a
Referrer-Policy incompatibility with strict Origin checking; `same-origin` now
preserves the correct origin on native forms, and email/code submission succeeds.
Mobile navigation, selected repository visibility, empty keys and exact-name purge
confirmation were checked. Evidence is under `.impeccable/review/`.

`cargo audit` refreshed the RustSec database and found no advisories in the 260
locked dependencies. The local release archive is built with `scripts/package`;
no release was published. The installer has syntax/read-only guard coverage only.
A fresh-host installation with actual systemd sandboxes, four separate OS UIDs,
SMTP TLS and external delivery, real ACME issuance/renewal and public browser
sign-in remains target acceptance. See [the browser runbook](web.md).

## Public product website candidate, 15 November 2026

The owner selected ItsyKit, GUI-first composition and explicit simplicity/Rust
messaging, then approved using the generated concept as layout guidance with the
real console screenshot at its natural proportions. The site preserves the
existing neutral/blue visual system. ItsyKit 0.22.0 validates all three pages,
layouts and metadata with `itsy status`.

Local HTTP and browser checks verify navigation, full-size image access, command
copying, local links/assets, the downloadable native package and matching SHA-256,
MIT inclusion, and denial of private configuration/layout/guidance paths. Desktop
1440px and mobile 390px captures show no horizontal document overflow; command
blocks scroll locally. Fresh browser resource entries contain no external hosts.
The canonical `mise exec -- bash scripts/check` also passes; dependencies are
unchanged from the refreshed advisory audit recorded above.

The current GitLab source URL redirects anonymous visitors to sign-in. The site
states that limitation; repository visibility and public release hosting are
pending owner direction. No site, release, DNS, active Git service or production
credential was changed. Actual fresh-host installer/SMTP/HTTPS acceptance remains
separate from this public website's local checks.

## Public website activation, 15 November 2026

The owner subsequently authorized the website at https://cpgit.codepilot.com and
its labeled Linux x86-64 installer preview. Native ItsyKit deployment activated
commit `087ca49` with a trusted HTTPS certificate. Public pages, canonical/SEO
metadata, download/checksum/range requests, private-path denial and browser
navigation/copying pass. All 35 previous host routes and policies were preserved;
all 36 registered hostname readiness probes pass. No Git-service upgrade or
source visibility change was made. See [the deployment report](deployments/2026-11-15-public-website.md)
for the artifact hash, local check retry, operational evidence and remaining
fresh-host installer/SMTP/service-HTTPS acceptance.

## Lightweight essentials, 15 November 2026

The essentials branch integrates the committed standalone console at `9f08ed8`
from `t3/server-gui-direction`; its separate unfinished website is untouched.
No live target, production credentials, DNS, client remotes, release or deployment
was changed. The GitLab origin/upstream remains unchanged; the CP Git snapshot
was not pushed.

Current local tools: Rust 1.99.1, Git 2.53.0, OpenSSH 10.2p1 Ubuntu-2ubuntu3.8,
bundled SQLite 3.54.1. The final candidate's `mise exec -- bash scripts/check`
passes formatting, strict Clippy, 32 Rust tests, the debug build, preflight,
dedicated/shared OpenSSH checks, real Git/SSH integration, backup recovery,
browser/SMTP integration, installer checks and the actual rootless namespace
byte/inode ENOSPC scenarios. The namespace step passed directly for this run;
the earlier host restriction recorded above is historical, not a substitute
used for this candidate. `mise exec -- cargo audit` refreshed RustSec (1,509
advisories) and found no known vulnerabilities across the 286 locked dependencies.

New recovery evidence (`python3 tests/backup.py`):

- Concurrent daemon ownership, absent stop assertion, existing output and failed
  purge intent refuse backup. A committed WAL-only policy change survives the
  consistent SQLite snapshot; raw WAL/SHM and the live ownership lock are absent.
- Per-file/manifest hashes, safe paths and compatibility are validated. Payload,
  manifest, truncation, trailing data, rehashed traversal and occupied destination
  failures leave the destination unchanged. Archives are private, with no overwrite.
- A disposable GPG-encrypted archive is copied out and back with pinned-host-key
  OpenSSH/SFTP. The original data tree is removed, then only the retrieved copy is
  decrypted/restored into a fresh tree. Refs, two-commit history, annotated tag,
  Unicode file, users, keys, ACLs, configuration, host identity and revoked
  fingerprint tombstones survive. Restored browser sessions are revoked and no
  root-created SQLite sidecars are retained. Native restricted upload-pack works
  for the authorized identity and fails for the revoked key; re-enrollment of
  that revoked fingerprint remains refused. Readiness returns after restart.
- This is a real encrypted transport/recovery rehearsal between separate
  loopback processes on one host, **not** evidence of a second physical host,
  real off-site retention or production identity/quota reconstruction.

New GUI evidence (`cargo test --locked`, `python3 tests/web.py`): OTP replay,
expiry/guess budgets, absent delivery, audit failure, peer UID, session rotation,
logout replay, account/email invalidation, production cookie flags/expiry,
Origin/CSRF, unauthenticated/cross-user reads and privilege escalation denial.
Wrong purge names and stale versions fail through the GUI without removing data;
repository admins remain unable to purge or promote themselves. Normal native
SSH/CLI flows remain covered by the unchanged real-SSH scenario.

Read-only browsing covers empty repositories, real imported content, more than
100 branches/files, multiple commit pages, exact Unicode/punctuation paths,
128-KiB text limits, binary files, symbolic-link text, malicious README sanitizing,
direct private-backend checks and denied reads immediately after ACL revocation.
A real failed native export appears with audit/recovery links. A separately
accepted export remains pending while an impossible configured free-space floor
parks it; status exposes the low-capacity warning and ready=false, then the job
completes after capacity policy is restored. No 202/replay is labeled completion.

T3 collaborative browser review used the existing approved design at 1440px,
390px and the user's original 1280px width. Six complete PNGs and the independent
Impeccable `ship` review are under `.impeccable/review/essentials/`. The malicious
README produced no active script/image/iframe and did not set its attack variable;
Unicode file navigation displayed escaped source. No document-level horizontal
overflow occurred; wide tables retain their own scroll. The documenter confirms
reuse of the established design system; pre-existing sidecar drift was preserved.

Remaining acceptance: separate OS-identity and volume/quota reconstruction on a
fresh host, actual off-server retention/retrieval under the operator's chosen
storage/encryption arrangements, and public HTTPS/certificate/SMTP verification.
Backups require stopped writers and an explicitly complete external-secret
inventory. Restore stages configuration for deliberate installation and never
starts service access. The five-second query/two-slot/size/page limits and
unsupported content are documented in [status and browsing](status-and-browsing.md).
The [security review](essentials-review.md) and [recovery runbook](backup-recovery.md)
record procedures and boundaries. No production acceptance is inferred from these
rootless and loopback checks.

## Public documentation and source publication, 15 November 2026

The owner authorized the simplified sticky translucent header, full ItsyKit-style
docs and public source at codepilotsf/cpgit. Reviewed essentials `79f053a` was
integrated through `6bbb147`; website implementation `8daa70b` was published to GitHub
and activated at https://cpgit.codepilot.com/docs. GitLab origin was preserved.
Full scripts/check and refreshed cargo audit pass; all 15 pages pass responsive
checks at 390/768/1440px and public HTTP/anchor/canonical/sitemap checks. Header
stacking, mobile disclosure, contained code scrolling and actual copying pass.
Independent review/documentation is complete. The public package bytes remain
unchanged and feature availability is explicit. The Git host was not contacted.
See [the publication report](deployments/2026-11-15-public-docs.md) for exact
commits, activation, shared-host preservation and remaining acceptance boundaries.
