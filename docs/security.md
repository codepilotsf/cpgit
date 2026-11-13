# Security boundaries and failure semantics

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
tokenizer interprets `SSH_ORIGINAL_COMMAND`. Only canonical upload/receive-pack
commands and strictly validated repository routes are accepted. Friendly names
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
No backups are implemented. Logical restore depends on retained healthy bytes.
Manual bundles are portability artifacts, not an automatic backup system.
