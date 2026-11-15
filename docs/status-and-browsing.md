# Status and read-only browsing

Service administrators have a **Status** navigation entry. It shows readiness,
free bytes/inodes, reservations, active Git sessions and pending/running/failed
operations. Each operation links to its state/phase/error and relevant audit.
The existing Storage page shows configured floors. Operation lists can be
filtered by status; pages remain bounded. Readiness retains capacity measurements
when space is low instead of replacing them with null, and reports not ready
when write admission is unsafe. A separate read-availability field distinguishes
this from daemon shutdown; repository-specific barriers still apply.

If storage admission is paused, inspect the correct volume, free bytes, inodes,
reservations, ownership and actual quota. Archive and recoverable deletion retain
bytes. Do not automatically purge, prune objects or remove unknown files. A
failed job's detail page explains the offline retry path and links to audit;
resolve the underlying error before retry. Purge remains irreversible and keeps
its access fence even after failure. Accepted/HTTP 202 work remains pending until
its durable operation reports completed. The interface never retries a failed
purge or declares a replay complete on its own.

Display-name changes preserve clone URLs. Clone-name changes retire the old
named URL; users must use the new name or the immutable UUID address. Storage
paths/UUIDs do not change. Archive permits reads but blocks writes; delete blocks
Git access with bytes retained; restore returns to archived under current policy;
purge cannot be restored and permanently reserves its UUID/names.

## Existing external health/backup checks

Use an existing host timer/cron and notification destination. Run the local CLI
as the daemon identity with a private token file; do not publish the management
socket or put a token in a URL. Example health script body:

```sh
set -eu
umask 077
gitsvc --config /etc/gitsvc/config.toml status \
  --token-file /secure/operator-token > /run/gitsvc/health-check.json
jq -e '.ready == true and .storage.safe == true' /run/gitsvc/health-check.json > /dev/null
gitsvc api GET '/v1/operations?status=failed' \
  --token-file /secure/operator-token > /run/gitsvc/failed-check.json
jq -e '.items | length == 0' /run/gitsvc/failed-check.json > /dev/null
```

A nonzero CLI/jq result should trigger the existing scheduler's failure alert.
The CLI reports transport/API failures with exit 1; a JSON `ready=false` needs
the explicit jq check. Use the existing HTTPS proxy's public check too when it
is part of the deployment. Review historical failed jobs deliberately: the
simple check stays failed until the operator's policy acknowledges them; it
does not hide old failures automatically. No new monitoring service is needed.

For backups, record the external job's successful exit, complete archive checksum,
encrypted off-server checksum, retrieval/decryption result and last full restore
rehearsal. Alert on job failure or a stale last-success timestamp using the same
existing scheduler. A file's presence or successful Git export is insufficient.
See [full-instance recovery](backup-recovery.md). Status has no fabricated last
backup timestamp because it cannot observe external storage or encryption keys.

## Repository browsing

Open a repository and choose **Browse files and commits**. It provides the
copyable SSH URL, default/selected branch, directory links/breadcrumbs, text or
Markdown previews and recent commits. Empty repositories explain how to push.
All reads use a current browser session and repository membership checked in the
daemon; revocation blocks later requests. A result already delivered cannot be
recalled. Archived repositories can be browsed; deleted/purged/fenced ones cannot.

Limits: two concurrent content queries; five seconds across each query; 2 MiB
native output per tree/branch query; 100 directory entries/branches per page;
128 KiB text/README preview; twenty commits/page, at most 1,020 recent commits
(the final page is page 50). Commit output is capped at 256 KiB. Git queries use
argument vectors, exact branch refs and resolved object IDs, a clean environment,
no replace objects, the immutable repository path and the existing shared lock.
The policy mutex is released for native work and permissions are rechecked
before returning. There is no shell, filesystem path from a browser, background
index, web editor or extra daemon.

Directory pagination is over a bounded immediate-tree listing, never a recursive
walk. Oversized directories show a clone suggestion; deadline/output failures
elsewhere show the existing unavailable/retry state. Large, binary and non-UTF-8
files show an explanation without loading their contents. UTF-8 Unicode names
are preserved and URL-encoded; non-UTF-8 filenames are flagged for SSH inspection.
Symbolic links display their target as text; submodules are labeled and require
a clone. Branch selection and navigation follow the current tip each request;
pagination across a concurrent push may shift. A displayed commit ID identifies
the snapshot used for that response.

Markdown uses CommonMark and an HTML sanitizer. Scripts, event handlers,
forms/iframes, dangerous URL schemes and DOM IDs/styles cannot become active.
Images and relative links are removed to avoid arbitrary same-origin requests,
tracking and misleading file navigation. Remote content is never fetched by the
server. Use an SSH clone for unsupported rendering, images, non-UTF-8 content,
very large trees, full history or diffs.
