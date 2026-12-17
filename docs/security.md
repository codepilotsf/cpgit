# Security boundaries and failure semantics

## Optional browser service

The owner selected a separate unprivileged web process. Its dedicated socket is
mode `0660` in a separate web group and checks the actual peer UID. The web UID
cannot use the daemon-only operator socket. It holds no operator token, SMTP
secret, policy database or repository filesystem access. The packaged systemd
unit additionally makes the Git data tree inaccessible to that process.

All people use the same user records. Service administration is a flag
independent of repository membership and sign-in method. Only service admins
can manage other users and admins. Users can manage their own keys. Admins
cannot disable or demote themselves. Use a dedicated `bridge` token for Hub
so staff synchronization cannot disable admins or manage their keys. Refresh
the existing Hub mapping after changing a mapped user’s admin status.

Email enrollment binds explicitly to an existing service user. The daemon owns
OTP hashes, attempt budgets, expiry, email delivery and browser-session hashes.
SMTP runs outside the policy mutex with bounded workers. Only a service admin
can request an invitation while creating a user in the browser. The daemon
checks the session and CSRF token, commits the account and sends the invitation
to the enrolled email address. The web process supplies its configured public
origin. The daemon validates its syntax and requires HTTPS except for loopback
development. Treat the invite as a sign-in credential. Anyone with a copy
can use it until it expires after one hour or the account signs in.
Disable email link tracking and avoid forwarding or logging invitations.

The daemon stores a domain-separated digest of the random 256-bit token in
the existing challenge table. The email places the token in a URL fragment,
outside the HTTP request target. Local JavaScript clears the fragment and
posts the token to preview the account email. Only an explicit confirmation
submits the acceptance form. Both POSTs require the configured origin and
login nonce. Opening or previewing the link cannot issue a session.
The daemon checks delivery, expiry, account version, enrollment, enabled
status and emergency denies again on acceptance. It invalidates outstanding
challenges and creates the audited session in a single transaction.
Recovery invalidates outstanding invitations along with one-time codes.

Browser sessions are separate from API tokens and expire 30 days after
sign-in for every role. They recheck current enabled/version, deny and
repository policy. User changes invalidate prior sessions and challenges.
The restricted web interface excludes operator-token creation and bridge actor
impersonation; ordinary management mutations retain their existing transaction,
version, idempotency and audit checks.

The public process enforces a configured Host and exact POST Origin, CSRF,
host-only HttpOnly/Secure cookies, bounded requests, no-cache responses and a
local-assets-only CSP. Automatic HTTPS fails closed on certificate errors;
proxy mode binds local HTTP with a fixed public HTTPS origin. Forwarded headers
cannot change that security context. Give production browser management its own
hostname. An already compromised user's mailbox or browser session can exercise
that user's current authority; this is not a second factor or a claim of safety
against compromise of root or the policy daemon.

Browser uploads use opaque IDs and bounded exact-offset chunks. Retained bytes
survive disconnects; five-minute inactive admission leases release reservations
without deleting data, and resume rechecks capacity. Consumed input uses the
existing import and purge ownership records. Export streams reauthorize each
bounded chunk and never give the web process an artifact pathname. A chunk
already authorized or sent cannot be recalled. See [browser operations](web.md)
for the complete contract and the separate target-host acceptance requirements.

The daemon account owns the policy database, control directory and repository
parents. Git workers can write repository leaves and known coordination locks,
but cannot replace repository roots, policy, hooks, configuration, or binaries.
A separate lookup account can reach only its own lookup socket. It does not need
the repository data group. Production startup validates separate identities,
trusted executable/hook paths, socket peer UIDs, a configured volume marker, and
the operator's hard-storage-boundary assertion. That assertion is not automatic
proof of a working project quota; installation must verify the actual boundary.

`gitsvc-login` is a root-owned symlink to the binary and is configured as the Git
account's login shell. It accepts exactly `-c 'gitsvc-session KEY_UUID'`, reads the
fixed `/etc/gitsvc/config.toml`, and invokes the dispatcher directly. No shell
tokenizer interprets `SSH_ORIGINAL_COMMAND`. The allowlist accepts canonical upload/receive-pack commands with validated
routes and one exact argument-free `cpgit-pr` command. The latter forwards
bounded JSON to the Git UID's session socket with the forced key ID outside
the client payload. It has no management token or arbitrary route. The daemon
derives the user from that key, rechecks revocation, denies and membership,
and restricts operations to the [agent contract](agent.md). Friendly names
resolve in the daemon to immutable UUIDs before the existing permission checks;
the worker receives only the authorized UUID and canonical path. Native Git receives an argument
vector and a clean environment; its ownership exception is restricted to the
authorized, immutable repository path. Packing threads and cache sizes are
explicitly bounded and configurable; Git protocol v2 has one allowlisted value.

OpenSSH must have `AuthorizedKeysFile none`, the fixed lookup command and its
separate account, and no competing `ForceCommand`. Authentication-only SSH prints
an identification message and opens no shell. The dedicated listener and shared
listener's Git restrictions disable
passwords, PTYs, startup files, forwarding, SFTP/SCP and obsolete RSA signatures.
Admitted keys are parsed Ed25519 or RSA ≥3072 bits. Fingerprints remain globally
unique after revocation. Comments never supply command options or identity.

## Sessions and revocation

Admission records durable intent and issues a 256-bit capability stored only in
the daemon's memory and the trusted worker/hook environment. It is bound to the
daemon boot, key, user, repository and operation. Workers do not open SQLite.
The receive hook rechecks committed policy before updates, examines quarantine
objects through native plumbing, then records requested refs durably. For the
separate policy UID to inspect native Git's initially private quarantine, the hook
opens only the canonical incoming directory without following symlinks, checks
its owner/data group, and grants that group read/traverse. It grants no access to
policy storage. Post-receive
records only Git-confirmed successful refs. Protocol stdout belongs to Git.

Wrappers check policy every 250 ms, and fail closed if a check fails or times out.
They track an unreaped native child handle, terminate its process group, escalate
to SIGKILL, then report completion. Admission tracks the wrapper with a Linux
pidfd. A lost wrapper or a daemon crash leaves affected repositories blocked until
the operator stops the listener/workers and runs offline reconciliation. The
service never signals an arbitrary persisted PID or declares an orphan drained
just because its heartbeat is old.

A revocation response reports the committed new policy and outstanding affected
sessions. Poll the key/session endpoints to distinguish policy enforcement from
completed session termination. Data already cloned cannot be recalled. A push
past its last hook check can race with a policy change; audit reconciliation
reports observed/unknown outcomes without claiming rollback or SQL/Git atomicity.

## Storage and coordination

Repository IDs determine disk paths. Display names and client routes are never
interpreted as paths. Publication uses Linux `renameat2(RENAME_NOREPLACE)`, file
and directory fsync, durable operation intents and restart reconciliation. Known
incomplete stages can be retried; unknown directories stay inaccessible and are
reported as quarantined in audit, without being adopted, moved or deleted.

Clone-name ownership is unique and immutable. A versioned repository-admin edit
may select a new active name, retiring the old route while retaining its reserved
ownership. Display-name changes do not change the route; archive/delete/purge
retain all reservations. New imports reserve a
new name without inheriting the source identity or permissions. The version-2
schema migration assigns names to all retained repositories in one audited
transaction; a failure rolls back the names and migration version together.
Schema 4 adds the `purged` lifecycle and tombstone timestamp without changing
storage paths. The legacy UUID route continues to resolve through the same
admission checks.

Permanent purge is a separate, explicit service-admin action, never a storage
remedy or automatic retention rule. It requires the current expected version, a
stable idempotency key, and the exact current display name. The durable intent
sets an all-operation barrier before any deletion; the worker then drains admitted
sessions, waits for running sibling jobs, takes the exclusive repository lock, and
removes only `repos/XX/UUID.git` plus export, staging and consumed-upload
directories owned by that repository. Removal rejects symlinks, unexpected files,
hard links and unsafe ancestors instead of following them. Each removed directory
is synced before it is unlinked; the canonical repository tree is removed last,
and success is recorded only after every target path is absent and its parent
directory is synced. Queued sibling jobs, including exports parked for storage,
are cancelled with an audited `superseded_by_purge` result when the intent commits;
offline retries cannot revive them behind the purge fence.
A crash or restart leaves the same intent retryable; a second
purge or concurrent job cannot pass the version/barrier checks.

The purge admission fence is durable, not per-job. A sibling lifecycle job that
completes or fails while a purge is pending cannot clear the all-operation
barrier, a failed or partial purge keeps the previous lifecycle label behind the
same barrier, and offline reconciliation or repair does not clear it. New export
download chunks are denied from the committed intent onward, including after a
failed attempt and restart; a chunk already being served is not drained. Because
purge only releases storage, it is exempt from the non-destructive free-space and
inode admission floor that would otherwise deadlock the low-capacity case it
exists for; the persistent-volume identity is still verified, the exclusive
repository lock is still required, and the exemption is audited. Tombstones
retain only UUID, display name, reserved routes, lifecycle/version, audit and the
purge replay record.

OS locks coordinate readers, writers, jobs and offline recovery. The policy mutex
is released during expensive job/content analysis; hooks recheck policy after
analysis. Transitions set admission barriers before draining sessions. An export,
maintenance or sibling lifecycle completion cannot clear a concurrent lifecycle
barrier, and cannot clear an unfinished purge intent.

Admission reserves temporary capacity for receives and one expensive job. Pack
stream limits, blob/ref/object limits, allocated-byte quotas, inode/free-byte
floors, child deadlines and periodic capacity checks are separate layers. Repo
allocation includes quarantine once. The service rejects symlinks and unexpected
hard links, counts archived/deleted data, and keeps an audit headroom floor.
Rejected packs already needed temporary disk space. These checks cannot guarantee
disk isolation; a bounded volume/project quota and patched native tools remain
required for deployment beside other applications.

## Explicit limits

All repositories share a Git OS account. A native Git vulnerability that compromises
that account can affect other repository data it can access. This is application
isolation, not a per-repository OS sandbox. Run the service on an isolated VM or
appropriately restricted container, keep native Git/OpenSSH patched, and expose
no untrusted local login, imported executable hooks/config, Docker socket, or
unrelated application directories/secrets.

Permanent purge removes service-visible repository files and artifacts; it is not
cryptographic or media sanitization. Filesystem journals, storage-device
remapping, host snapshots outside the service, and copies already cloned or
exported by users are outside its control. Never describe purge as secure erase.

The SQLite audit log is append-only through application routes and protected by
update/delete triggers; it is not tamper-proof against the database owner or root.
Offline full-instance recovery archives are described in [backup recovery](backup-recovery.md).
Logical repository restore still depends on retained healthy bytes. Manual bundles
are portability artifacts. Archives contain secrets and require encryption,
off-server retention and a verified recovery inventory.

## HTTPS source imports (current source)

URL imports are service-admin-only, retain audited operation/repository ownership,
and recheck the initiating administrator version/denies before fetch and atomic
publication. A distinct short-lived fetch UID uses native Git through an
origin-restricted CONNECT tunnel pinned to validated public addresses. Redirects
and other transport protocols are disabled; TLS is verified. Private tokens use
a sealed anonymous askpass descriptor, never Git argv/config or persisted job
metadata. The daemon validates the received bundle independently. See
[url-import.md](url-import.md) for exact limits, crash/retry/purge behavior,
systemd filesystem isolation and separately authorized upgrade requirements.
