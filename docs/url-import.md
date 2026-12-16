# Import from an HTTPS Git URL

In the current source, service administrators can choose **New repository →
Import from URL**. Enter a canonical HTTPS clone URL, a display name and an
optional clone name. Any publicly reachable HTTPS Git host is supported; there
is no provider allowlist. Publicly reachable self-hosted instances work too.
This feature requires the separately configured fetch worker described below.
It is not included in the immutable published 0.1.0 installer preview.

For a private source, enter its username and a temporary token restricted to
reading that repository. A blank username uses `git`; use the username required
by the source host when it differs. Token permissions are controlled by the
source host: cpgit cannot prove that an entered token is read-only. Revoke it
after import. Do not embed credentials, signed queries or fragments in the URL.

The importer copies native Git branches, tags and reachable history into a new
private repository. It discovers the advertised default branch and object format.
An empty source uses its advertised unborn branch when available, otherwise
Git's fallback branch. No existing repository is overwritten. Issues, reviews,
permissions, CI configuration, submodule contents and LFS objects are not copied.
Reachable LFS pointers fail validation for an explicit external-data decision.

## Completion and retry

An accepted request returns an operation, not a completed import. Watch its page
until **completed**, then inspect the repository and clone it to verify the refs.
Native bundle checksum, ref, fsck, object/blob and repository quota checks run
before publication. Current administrator authority and emergency denies are
checked both before fetching and immediately before publication.

A failed URL-import operation has a **Retry import** link for service admins.
Reenter a fresh token when needed; retry preserves the same operation, immutable
repository ID and clone name. The source URL stays fixed. A corrected URL requires
a new import. Credentials expire in memory after fifteen minutes and are lost
on daemon restart. A fully fetched worker result or registered bundle can resume
without the former token. An unfinished fetch after restart requires explicit
retry, even for a public source. Offline recovery retry cannot reenter a token.

Files left by failed attempts, interrupted receipts and completed input artifacts
are retained. Native Git may discard its own unfinished transfer scratch data. They belong to the repository and are removed only by its existing,
explicit service-admin permanent purge. Archive/delete/restore keep them. There
is no background cleanup, mirroring, synchronization or fetch scheduler.

## Network and credential boundary

Only HTTPS is enabled. Every resolved source address must pass the public-address
check; loopback, private, link-local, metadata-service, mapped private IPv4 and
special-purpose addresses are rejected. A bounded local CONNECT tunnel permits
only the original hostname/port and connects to those validated addresses,
preventing DNS rebinding and cross-origin dumb-HTTP alternates. Redirects are
errors: use the destination's canonical clone URL. TLS certificates are verified.
There is no production custom-CA or insecure-TLS override in this version.

Native Git runs in a short-lived `gitfetch` process with a separate UID. It has
no policy database, SMTP/operator credentials, repository storage or web TLS
state. A root-owned systemd listener accepts only the daemon UID; the daemon
streams the resulting bundle through that private socket and validates it again.
The web process receives no worker filesystem paths. The daemon's management
API remains Unix-socket-only.

The temporary token travels through the authenticated private socket and a sealed
anonymous descriptor to the fixed askpass helper. It is absent from Git argv,
environment values, saved Git configuration, archives, audit metadata and native
Git diagnostics. Native stderr is discarded. Idempotency records retain only the
request digest and safe operation receipt. Memory/process compromise can expose
credentials used by that process; use short-lived, narrowly scoped source tokens.

The fetch has a bounded deadline, output, child process group, open files,
single-file size and allocated working bytes. Input defaults to at most
`min(repository quota, max_receive_pack_bytes, worker max_bytes)`. The worker
monitors a working-byte budget of three times that input allowance across
attempts; a failed import that exhausts it requires operator review. Periodic
checks can overshoot; the filesystem remains the hard boundary. The daemon reserves six times the
input allowance while executing. These controls supplement the required hard
data-volume boundary; they do not replace it.

## Fresh installation and existing-service upgrade

The fresh-host installer now creates five distinct users and includes
`gitsvc-fetch.socket`, `gitsvc-fetch@.service`, `config/fetch.example.toml` and the
fixed `gitsvc-askpass` symlink. The listener is socket-activated, with one active
fetch connection. There is no new always-on daemon. Fresh installations put
daemon, dedicated SSH, web and activated fetch workers in `gitsvc.slice`, with
an aggregate 640 MiB/one CPU/256-task ceiling; child limits cannot add to it. Fetch artifacts live on the
existing bounded data volume under `DATA_ROOT/source-fetch`, mode 0700 owned by
`gitfetch`. The worker unit bind-mounts that directory at `/var/lib/gitsvc-fetch`
without granting traversal through the daemon's private data root.

An activated installation requires a separately authorized upgrade, never the
fresh installer. Review and prepare these changes before target work:

1. Take a verified offline backup with the matching old binary. Preserve a
   schema-compatible rollback binary and all policy/SSH/SMTP/TLS/ref evidence.
2. Create a distinct unprivileged `gitfetch` user/group. Confirm its UID/GID differ
   from daemon, Git, lookup and web identities; give it no supplementary groups.
3. Create the fetch subtree on the verified data volume and the root-owned bind
   destination. Adapt `RequiresMountsFor` and the bind source to the real mount.
4. Install a root-owned askpass symlink to the reviewed executable. Install the
   nonsecret fetch configuration root-owned, group `gitfetch`, mode 0640; set
   actual numeric UIDs and limits. Set `fetch_socket` in the daemon config to
   `/run/gitsvc-fetch/fetch.sock`. The socket parent must be root-owned, not writable
   by the daemon; its socket belongs to `gitctl` with mode 0600.
5. Install/review the socket and worker units. Include daemon, SSH, web and all
   activated fetch workers within the existing aggregate cgroup ceiling. Do not
   simply add the worker's child limit on top of the host's agreed budget.
6. Run unit/configuration checks; stop the affected services and migrate with the
   reviewed binary. Schema 6 adds an audited `url_imports` table, containing only
   safe source metadata and operation/upload ownership. The current binary also
   applies [schemas 7 and 8 for pull requests and admission controls](pull-requests.md). Older binaries refuse
   newer schemas. Never remove migration rows to downgrade. Start the socket
   and services.
7. Verify actual distinct-UID filesystem denial, public/private fetch, blocked
   destinations, delivered OTP/current permissions, native Git refs and both SSH
   listeners on the target. Disposable tests are not production acceptance.

Backups must stop the fetch socket and every activated worker as well as existing
writers. The full data-root backup includes retained fetch data, locks and purge
tombstones. Inventory the fetch config, units, numeric identity records and bind
mount layout. In-memory source tokens are intentionally unrecoverable. Restore
older archives with their matching binaries before upgrading. The
current backup commands require schema 8.
