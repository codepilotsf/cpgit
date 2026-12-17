# Status and read-only browsing

Service administrators have a **Status** navigation entry. It shows readiness,
free bytes/inodes, reservations, active Git sessions and pending/running/failed
operations. **View all jobs** opens the full history, including completed jobs.
Each operation links to its state/phase/error and relevant audit.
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

The Repositories list opens active and archived repository names directly on the
**Code** tab. Deleted and other repository names open their details. Service
admins also have a **Details** link on each row for the summary panel. Members
see a full-width list. Browsing shares **Code**, **Commits** and **Settings**
(**Details** for readers and writers) tabs that preserve the selected branch,
one compact repository heading with state and current access, and a slim branch
toolbar. The copyable SSH clone URL appears at the repository root and is not
repeated on nested paths, history, commit details or settings. Empty repositories
explain how to push.

**Code** shows the latest commit bar joined directly to a compact folder-first
file listing (folders, files, symbolic links and submodules use small inline SVG
icons); a single file omits the latest bar. The directory root omits a
root-only breadcrumb; nested directories and files keep an accessible breadcrumb
trail. Pagination help appears only when another page exists. The current
directory’s README follows the listing with a compact header and **Raw** and
**Copy contents** controls together. Text files show line numbers and lightweight
syntax highlighting; **Raw** shows the escaped source, and **Copy contents**
copies the exact text, including a leading newline and Markdown source.
Markdown documents render as CommonMark with raw HTML omitted and the output
sanitized by Ammonia; active content, DOM IDs/styles and images are excluded.
Relative Markdown links are percent-decoded, resolved against the rendering
document’s directory (including nested `../` while remaining inside the
repository) and re-encoded into same-repository, same-branch browse URLs. Safe
HTTP(S) links remain supported through the sanitizer. Links with other schemes,
protocol-relative/absolute paths or repository-escaping paths keep their text
without an `href`. Link destinations, titles and total rewritten link output are
bounded to prevent repeated-reference or long-path expansion; remote content is
never fetched by the server.

**Commits** is a separate paginated history view (also used for legacy
`commit_page` links) with up to twenty linked summaries per page. A full commit
ID opens its detail view: author, timestamp, message, changed-file totals and
collapsible unified per-file diffs with added/deleted line tints and native
disclosure markers aligned with the filename. Commits with no changed files show
an empty state; binary files are labeled; oversized or unparseable diffs show an
unavailable explanation while commit metadata remains available. Merges compare
with their first parent and roots with the empty tree.
All reads use a current browser session and repository membership checked in the
daemon; revocation blocks later requests. A result already delivered cannot be
recalled. Archived repositories can be browsed; deleted/purged/fenced ones cannot.

Limits: two concurrent content queries; five seconds across each query; 2 MiB
native output per tree/branch query; 100 directory entries/branches per page;
128 KiB text/README preview; twenty commits/page, at most 1,020 recent commits
(the final page is page 50). Commit metadata and each diff stats/patch query are
capped at 256 KiB. Each native Git child has a 512 MiB address-space limit.
Git queries use argument vectors, exact branch refs and
resolved object IDs, a clean environment, no replace objects, the immutable
repository path and the existing shared lock. The policy mutex is released for
native work and permissions are rechecked before returning. There is no shell,
filesystem path from a browser, background index, web editor or extra daemon.

Directory pagination is over a bounded immediate-tree listing, never a recursive
walk. Folders sort before files. Oversized directories show a clone suggestion;
deadline/output failures elsewhere show the existing unavailable/retry state.
Large, binary and non-UTF-8 files show an explanation without loading their
contents. UTF-8 Unicode names are preserved and URL-encoded; non-UTF-8 filenames
are flagged for SSH inspection. Symbolic links display their target as text;
submodules are labeled and require a clone. Branch selection and navigation
follow the current tip each request; pagination across a concurrent push may
shift. A displayed commit ID identifies the snapshot used for that response. Use
an SSH clone for unsupported rendering, images, non-UTF-8 content, very large
trees, full history or unavailable diffs.
