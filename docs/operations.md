# Operator runbooks

These are operator instructions. The authorized loopback installation on
`git.codepilot.com` is recorded in [the rehearsal report](rehearsals/2026-11-03-droplet.md).
The subsequent owner-authorized public listener is recorded in
[the activation record](deployments/2026-11-03-public-activation.md).
The subsequent named-URL, shared port-22 and Hub deployment is recorded in
[the upgrade record](deployments/2026-11-04-friendly-urls.md).
Production/client-remote migration is still a separate step.

## Installation and bootstrap

For the new standalone GUI package, see [browser installation](web.md). Its fresh
installer refuses existing installations and service accounts. Do not use it or
the rehearsal installer as an upgrade path for the activated service. Existing
identity enrollment, schema compatibility, separate web UID, SMTP permissions and
both HTTPS modes are described there. The manual headless procedure below remains
supported when browser management is not configured.

1. Inspect the actual Linux host, patched Git/OpenSSH versions, CPU/memory limits,
   native SSH account policy and persistent filesystem. Keep SQLite on a local filesystem, never NFS. Build the release binary
   with the pinned toolchain and `cargo build --locked --release`.
2. Allocate a dedicated bounded volume or a verified project quota for the complete
   Git data area. Include SQLite/WAL, repositories, quarantine, staging, uploads,
   exports and maintenance headroom. A bind mount alone does not set a disk quota.
   Confirm free bytes/inodes and test real exhaustion on disposable storage first.
3. Establish distinct unprivileged `gitctl`, `git`, and `gitlookup` identities and
   separate `gitdata` and `gitlookup` groups. The daemon belongs to both groups;
   `git` belongs to `gitdata`; `gitlookup` must not belong to `gitdata`. Substitute
   the actual numeric IDs in the configuration. Keep the Git account free of
   general local logins and a root-owned, read-only home. Verify distribution-specific account-lock behavior with
   real public-key authentication; do not enable password login as a workaround.
4. Install a root-owned, non-group-writable binary at `/usr/local/bin/gitsvc` and
   a root-owned symlink `/usr/local/libexec/gitsvc-login` pointing to it. Set the
   Git account's login shell to that restricted entry. The fixed configuration
   path is `/etc/gitsvc/config.toml`; make it root/daemon-owned and readable by the
   three service identities, with no group/other write permission. It contains no
   management secret. No client environment may select another configuration.
5. Mount the actual persistent volume. Create its daemon-owned data root with
   mode `0750` and group `gitdata`. Write a newly generated UUID to `.volume-id`
   on that volume, mode `0640`, daemon-owned with group `gitdata`. Configure the
   same `volume_id`. Do not put the marker on the underlying empty mountpoint.
   Set `storage_boundary_confirmed=true` only after verifying the actual boundary.
6. Install fixed hooks by deliberately running `gitsvc install-hooks` as the
   intended owner of the new hook directory. Its only entries are symlinks named
   `pre-receive` and `post-receive` to the installed binary. The Git account must
   not own or write the hook directory or its ancestors. Do not copy source hooks.
7. Before first bootstrap, root must create `/run/gitsvc` with daemon ownership,
   group `gitdata` and mode `0711`; systemd creates it on later service starts.
   As `gitctl`, deliberately run `gitsvc init` to initialize policy and obtain the
   one-time operator token. Store only that token in a mode-0600 file outside the
   checkout. The command refuses an existing user store. Treat terminal output as
   a secret. No bootstrap credentials are shipped or pre-created by this repo.
8. Install the [daemon](../packaging/systemd/gitsvc.service) unit. For a separate
   port-2222 listener, also install the dedicated
   [SSH unit](../packaging/systemd/gitsvc-ssh.service), adapting both to the
   host. The templates propose 512 MiB daemon and 1536 MiB SSH-worker cgroup limits;
   these are ceilings, not reserved RAM or minimum host requirements. The tested
   1 GiB profile uses a shared 640 MiB cgroup and smaller child ceilings, as recorded
   in the target report. Both
   units kill their complete cgroups when stopped. For shared port 22, follow
   the section below to retain separate account policy and worker limits.
9. For the dedicated listener, provision persistent root-only SSH host keys in `ssh-host-keys/` without
   exposing them to Git workers or including them in repository exports. Adapt
   [the dedicated listener](../packaging/sshd_config). Confirm the installed
   OpenSSH privilege-separation directory (on inspected Ubuntu, `/run/sshd`) is
   present with appropriate root ownership. Set `public_ssh_port=2222` for this
   profile; the example now advertises shared port 22. Never replace the host configuration.
10. Run the installed `sshd -t -f /etc/gitsvc/sshd_config` and inspect `sshd -T`
    with the intended connection parameters. Verify `AuthorizedKeysFile none`,
    the dedicated key-lookup user, no competing ForceCommand, no password/PTY/
    forwarding/SFTP access and modern key algorithms. Validate account separation:
    Git cannot read `control/` or write configuration, binaries, hooks or repo
    parents; lookup cannot access repositories; neither can reach management.
11. Start only in the separately authorized isolated environment, then rehearse
    reader/writer/nonmember access, a push, archive/restore, an export/import, a
    restart and the largest repository within the selected resource envelope.
    Verify the management endpoint is local only. Public hostname/port and any
    endpoint/client changes need their own explicit approval.

The daemon holds an exclusive service ownership lock and creates separate sockets:
management mode `0600`, session/lookup mode `0660` with their respective groups,
runtime parent mode `0711`. Control storage is `0700`. Repository leaves use the
Git data group and setgid directories; new Git files retain daemon access through
shared-repository configuration and worker umask. Host keys persist across upgrades.

## Shared SSH on port 22

The owner selected a shared OpenSSH listener for Git and administration. The
[Git account rules](../packaging/sshd_git.conf) apply only to `git`. The live
droplet now uses this arrangement, with the old port-2222 listener retained for
existing remotes. The deployment record describes its host-specific PAM and
resource configuration; the generic rules alone do not establish those limits.

Before deployment, inspect the host's complete effective SSH configuration and
PAM/session setup. Append the rules at the **end** of the host configuration;
placing a `Match` block in an early distribution include can put later global
directives in an invalid context. Existing earlier matching blocks take precedence,
so use `sshd -t` and `sshd -T -C user=git,host=HOST,addr=CLIENT_IP` on the candidate.
Compare effective settings for every actual administrative user before and after.
Preserve their authentication and access policy; if `AllowUsers` or `AllowGroups`
is present, deliberately admit the `git` account without removing administrators.

Confirm global-only `PermitUserEnvironment no`, no unsafe accepted environment
variables or `SetEnv` overrides, and the restricted root-owned Git login shell.
The Git rules disable ordinary authorized-key files, SSH CAs, alternate auth,
PTYs and forwarding while retaining the service's per-key forced command. Key
lookup still rejects RSA keys below 3072 bits even if the host's global RSA
minimum differs. Keep management Unix-socket-only and the separate service UIDs.

Git workers started by host SSH will no longer inherit `gitsvc-ssh.service`'s
cgroup or filesystem restrictions. Before exposing this path, establish and verify
a bounded session cgroup for the Git UID with memory/CPU/PID limits, writable
paths and complete worker termination. On a host using `pam_systemd`, inspect
actual Git-session membership before relying on a `user-UID.slice` limit; merely
writing a drop-in does not prove SSH workers enter it. Preserve a combined budget
with the daemon (the current droplet's tested ceiling is 640 MiB), and recheck
cross-account filesystem/socket boundaries. Offline recovery must block new Git
logins and stop **all** Git workers from both listeners; stopping only the old
dedicated unit is insufficient. Do not stop administrative SSH for Git recovery.

Keep an existing trusted admin session open during activation. Preserve existing
host keys: shared port 22 presents the host listener's identity, which may differ
from the dedicated Git listener's identity. Verify that fingerprint through the
trusted operator channel before fresh client access. Keep port 2222 available for
existing remotes during the transition; the new dispatcher accepts UUID and named
routes on either listener. Set `public_ssh_port=22` only once that endpoint works.
No DNS or existing remote changes are required to support the new URLs.

Target acceptance requires real external personal-key clone/push on port 22,
reader/nonmember denial, no shell/PTY/SFTP/forwarding, preserved admin access,
current-policy revocation and lifecycle behavior, worker resource/termination
boundaries, restart persistence, and the old port-2222 URLs. Use the selected
Gestalt Haus test repository for writes; retain the cpgit snapshot. Keep original
configurations for rollback and preserve policy, host keys and repository bytes.
Never run the disposable rehearsal installer or failure tests on the live service.

### Current droplet session boundary

The deployed Git UID is 994. The Git-only Match block selects
`PAMServiceName cpgit-sshd`. `/etc/pam.d/cpgit-sshd` preserves the host SSH PAM
stack but includes `cpgit-session` instead of `common-session`. That session copy
uses `session required pam_systemd.so class=background`, so a system-account Git
login must enter a logind session scope. Root and bridge PAM selection is unchanged.

The persistent `user-994.slice` caps the combined daemon, legacy listener and
shared-listener workers at 640 MiB, one CPU and 256 tasks. Both Git units select
that slice in `60-shared-git.conf` service drop-ins and retain their smaller child
limits. Git lingering and `StopWhenUnneeded=no` keep logout from stopping the
daemon siblings. The slice's `90-cpgit-limits.conf` drop-in explicitly sets
`TasksMax=256`: this distribution's generic `user-.slice.d/10-defaults.conf`
otherwise overrides the value in the main slice unit. Inspect the effective
drop-ins and actual `memory.max`, `pids.max` and `cpu.max` after changes.

A real upload-pack worker was observed under
`/user.slice/user-994.slice/session-364.scope` with those parent ceilings, and
readiness survived logout. These paths and IDs describe this host; inspect actual
identities and PAM behavior before applying the arrangement elsewhere. No live
OOM/failure injection or reboot was performed during this upgrade.

## Friendly-route upgrade

With deployment authorized, drain Git access and stop the daemon/workers before
installing the new binary. Its first policy open upgrades schema 1 to 3 in audited
migration transactions and records clone names and their permanent ownership.
Inspect repository detail/list
responses and the `repository.clone_name` audit events. Storage UUIDs, permissions,
refs and legacy routes remain intact. Older binaries reject schema 3; do not
attempt a downgrade by deleting route records or editing migration versions.
Listener rollback can retain the new binary and old URLs without a database downgrade.

## Users, keys and permissions

Use the authenticated API/CLI in [api.md](api.md). New service users have no grant.
Create personal Ed25519 or RSA ≥3072-bit keys with an explicit human label.
Never paste `authorized_keys` options, private keys or certificates into key input.
Replace a repository's local ACL atomically with its current expected version.
Repository admins cannot create service administrators or change service quotas.
Writers can force-push and delete refs; protected branches are deliberately absent.

## Emergency revoke

Revoke a key, disable a user, remove a membership or set a deny-only emergency
override. The response reports the committed policy and outstanding affected
sessions. Poll the key/session status; do not call it fully enforced until the
sessions have ended. A client can retain already cloned data and a final ref
update can race with revocation. Confirm outcomes in audit rather than guessing.

If the daemon cannot start: stop both units and all worker cgroups, use the
restricted offline commands below, and restart only after resolving the fault.

## Archive, delete and restore

Read the current repository version, then submit the lifecycle action with an
idempotency key and expected version. Wait for its operation to finish. Archive
blocks/drains writers while reads remain authorized. Delete drains all access and
retains the same disk path and route. Restore validates retained storage and
returns to archived; unarchive is a separate action. Neither archive nor delete
releases quota/storage.

## Permanent purge

Permanent purge is the only operation that releases repository storage. It is
reserved for a service admin and is not a routine low-disk remedy:

```sh
gitsvc api GET /v1/repositories/REPOSITORY_UUID --token-file /secure/operator-token
gitsvc api POST /v1/repositories/REPOSITORY_UUID/purge \
  --token-file /secure/operator-token \
  --if-match VERSION --idempotency-key purge-UUID \
  --json '{"confirm_name":"Exact current display name"}'
```

The name must match character-for-character and is checked together with the
expected version before the intent is written. Reject a wrong, stale or unknown
request rather than retrying with guessed values. The operation sets an
all-operation barrier, drains every admitted session, waits for running sibling jobs,
holds the exclusive repository lock, and removes the canonical UUID tree and its
repository-only export/staging/consumed-upload data. It follows no symlinks or
arbitrary paths and records completion only after the paths are absent. Purge is
exempt from the ordinary free-space/inode admission floor because it only
releases storage; the persistent-volume identity and the exclusive repository
lock are still required, and the exemption is audited. Queued sibling jobs are
cancelled with an audited `superseded_by_purge` result, including exports parked
for storage; running jobs must drain. Offline retries cannot revive cancelled
work while the purge fence remains. Physical I/O failures can still prevent the
audit or state writes and must be resolved before completion is possible.

Poll the operation. `completed` is irreversible: restore, export, maintenance,
metadata/membership edits and all SSH routes stay denied; the UUID/name/route
tombstones and audit/replay records remain. Clone names are never reused. The
idempotency key can be replayed safely and remains stored; a replay returns the
original `202`, so always poll the operation instead of treating it as success.
Do not reuse an old key for a different body or repository. If the operation
fails, keep the barrier and use offline retry only after fixing the reported
storage/permission fault; never remove an unknown path by hand. Until a retry
completes, reads, writes and residual export downloads remain denied, including
after a restart. Purge is not secure media erasure and cannot recall clones or
exports already downloaded.

## Quota increase or low storage

Inspect `/v1/storage`, repository measurements, filesystem free bytes/inodes and
current reservations. A service admin may raise a repository quota with an
expected version, within the actual volume capacity. Keep global headroom intact.
Larger imports have a separate bundle path; do not turn off the normal push limit
to move a large source repository. Account for temporary copies and repacking.

If disk/inodes are low, stop admitting expensive work and investigate allocation.
Exports expire only when their service-owned idle lease ends; uploads/staging are
retained for diagnosis/retry. Remove temporary data only after proving ownership
and that no live operation needs it. Never purge a repository merely to make
space, prune Git objects, clear audit, or remove an unknown directory; purge is
irreversible and only frees the repository it names. A purge that was already
authorized still proceeds below the admission floor, so restore capacity for
everything else while letting that intent finish or be retried. After restoring
capacity, verify readiness, inspect failed operations and explicitly retry them.
Real SQL/audit failures deny mutations rather than fabricate success.

## Interrupted import, export or provisioning

Poll the durable operation. A validation failure leaves a bounded error code and
an audit event, without copying native stderr or credential-bearing paths into the
response. Validate bundle prerequisites, checksum, full supported ref map, object
format, blob/object limits, LFS requirements, quota, filesystem health and headroom.
Imports never overwrite an existing repository. Partially initialized storage is
inaccessible. Publication after rename/before SQL completion reconciles on restart.
Unknown directories are reported as quarantined through audit and remain untouched.

Measure source objects with `scripts/prepare-rehearsal-bundle.py` before sending
an artifact. An old repository-size inventory does not establish its largest
uncompressed blob. Keep the normal blob policy unless the owner explicitly
authorizes a scoped exception; do not disable safety checks to import legacy data.

Fix the cause, stop the service/listener/workers, then invoke offline retry.
If an operation cannot be safely completed, inspect its retained bytes; use the
explicit repair command only for a validated errored repository. Repair preserves
data and makes it archived; it does not invent missing objects or restore grants.

## Stuck session, crash or audit failure

An absent heartbeat does not prove that a native child stopped. A lost wrapper or
an interrupted daemon leaves affected repositories behind an admission barrier.
Stop the Git listener and all its worker processes/cgroup, stop the daemon, then
run offline reconciliation. This conservative recovery requirement avoids unsafe
PID-based termination after a restart. Ref outcomes are labeled confirmed,
reconciled, not observed or unknown as appropriate. Accepted refs are never rolled
back automatically because a later audit write failed.

After a SQL/disk fault, restore capacity/permissions without replacing the policy
database, run integrity checks, reconcile, then verify readiness and audit. Do not
switch to an unaudited emergency Git mode.

## Offline recovery commands

All mutations require the daemon's UID, the exclusive service lock and an explicit
`--workers-stopped` assertion. That flag is the operator's assertion after stopping
the SSH listener and workers; the CLI does not claim to prove an empty external
OpenSSH cgroup itself. Commands refuse concurrent daemon ownership.

```sh
gitsvc recover --workers-stopped reconcile
gitsvc recover --workers-stopped revoke key KEY_UUID
gitsvc recover --workers-stopped revoke token TOKEN_UUID
gitsvc recover --workers-stopped deny user USER_UUID 'operator reason'
gitsvc recover --workers-stopped clear-deny DENY_UUID
gitsvc recover --workers-stopped restore-admin USER_UUID
gitsvc recover --workers-stopped bootstrap-token
gitsvc recover --workers-stopped retry OPERATION_UUID
gitsvc recover --workers-stopped repair REPOSITORY_UUID
```

Bootstrap-token prints a new secret once; it does not reveal stored tokens or
silently revoke existing ones. Restore-admin changes only the named existing
user; an emergency deny still needs its own explicit clear. Recovery actions are
audited. No command imports old ACLs or initiates deletion; `retry` may resume an
already-authorized purge operation after its fault is fixed.

## Maintenance, upgrade and relocation

Request `maintenance` with `mode=check` for full native fsck, or `mode=repack` for
a conservative `git repack -d`. These jobs share normal locks, capacity admission
and the single expensive-job worker. There is no request-path auto-GC, aggressive
repack or immediate pruning. A successful check validates data; it does not repair
corruption or replace a backup. Diagnostic logs may be rotated by the host with
size limits; audit records are retained indefinitely by this version.

For upgrade: stop the dedicated listener, drain/terminate its workers, stop the
daemon, verify ownership/integrity, replace only the reviewed versioned binary,
validate config/schema compatibility and restart in that order. Keep host keys,
data and volume identity persistent. Schema migration is versioned; unknown schema
versions fail startup instead of being guessed at.

Relocation is explicitly initiated offline maintenance. Stop writers/workers and
daemon, checkpoint/close SQLite cleanly, copy complete persistent state including
host keys, verify ownership, hashes, refs and fsck on the destination, adapt the
confirmed storage boundary/IDs, then switch endpoints only when authorized. Do not
copy a live SQLite file alone. Use the [offline full-instance backup/recovery runbook](backup-recovery.md) for
disaster recovery. There is no built-in scheduler or replication system.
