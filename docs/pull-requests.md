# Pull requests

CP Git stores proposals, events and operation receipts in its policy database.
Each proposal belongs to one immutable repository UUID. Numbers start at 1 per
repository. Changing a display name or retiring a clone address has no effect
on this identity. A client can display a link built from the UUID and number.
Neither hostnames of review clients nor their local account IDs belong here.

## Review policy

| Current membership | Read | Create and comment | Review another author | Edit, close, reopen | Merge |
| --- | --- | --- | --- | --- | --- |
| None, disabled or emergency denied | No | No | No | No | No |
| Reader | Yes | No | No | No | No |
| Writer | Yes | Yes | Yes | Own | No |
| Repository admin | Yes | Yes | Yes | Any | Yes |

Archived repositories are read-only. Transitions, soft deletion and purge
deny access. The authenticated API service may assert a regular user UUID.
Every request checks that user's current membership. Neither the API caller's
admin rights nor a client application's staff roles confer source access.
The audit actor is the user. Details identify the calling service account.
Audit records exclude titles, patches, discussion and credentials.

A reviewer can change their decision by approving the same pair of tips.
Any outstanding request for changes on that exact pair blocks the merge.
The latest decision per reviewer counts. A new pair has no inherited decisions,
and restoring identical tips restores the decisions on those commits.
An admin can explicitly merge without an approval, including their own work.
Self-review is rejected. Direct Git pushes retain their existing rules.
PR review does not protect branches against direct writes.

## Comparison and integration

Comparisons resolve two distinct existing branch refs. The proposal covers
the unique merge base through the source tip. A missing branch, unrelated or
ambiguous history, an empty tree change or an already integrated source cannot
be merged. Divergence means the author must update the source branch. It does
not establish a content conflict. A merge updates the target directly to the
reviewed source, leaving the source intact. No checkout or merge commit occurs.

### Integration outside Hub

After an SSH push the daemon checks open proposals in the background. It
also checks on startup and retries periodically. A confirmed target update
since creation or reopening must match the current target, and Git must
prove the current source tip is reachable from it. This covers fast-forwards,
merge commits and a target that has advanced further. A later source-only
push, missing branch or inconclusive comparison leaves the request open.
A squash or rebase without the original commits cannot prove ancestry.

The service closes a qualifying request without writing refs or granting
the SSH client any review permissions. It records an `external_integration`
event with the pusher and both tips and a `pull.external_integration` audit
entry correlated with the receive session. The state, event and audit
commit together. Look under **Closed** for these requests. **Merged** and
the merge receipt remain specific to the trusted merge operation.

### Comparison history and limits

Live open and closed comparisons follow the branches. Merged views use the
recorded pair and report live tips separately. Earlier events keep object IDs,
not copies or hidden refs. If Git no longer has those objects the historical
patch cannot be reconstructed. A diff or log that cannot be read safely is
marked unavailable. Fetch and inspect locally, then split an oversized change
for review. V1 blocks merging an unavailable patch. The service returns at
most 50 commit summaries, 128 KiB each of patch and numstat, and 32 KiB of
commit text. Native path quoting and binary notices are preserved. Two
comparisons can run at once. Git children have a 512 MiB address-space limit,
bounded output, CPU and wall time. The analysis deadline is eight seconds.
Storage measurement has its own bounded filesystem scan. Clients should handle
temporary failures and timeouts without inferring a write outcome.

## Operator sequence

1. Test on an isolated copy first. Verify distinct service users, data group,
   Git reference fsync support, writable shared refs and reflogs, control
   headroom, physical quota and recovery access. Drain SSH workers, management
   writes and jobs. Stop the service and take a consistent, protected,
   restore-tested snapshot of the policy database including WAL and associated
   repository storage. Git bundles omit PRs and policy.
2. Upgrade the daemon first. Opening the store applies each migration in
   an audited transaction. Schema 7 adds pull requests. Schema 8 records
   job actors and daily admission counters. Drain queued work before upgrading
   so legacy jobs need no actor reconstruction from audit history. Versions 5 and 6 belong to web sign-in and URL imports.
   Disposable databases from the earlier PR candidate with a different version
   5 layout must be recreated. Keep the matching old binary for restoring
   the pre-upgrade archive. No ref rewrite or repository import is needed. Check
   health, a disposable comparison and existing management operations. Upgrade
   each restricted client adapter next, then its UI. Older clients can keep
   using existing routes. An old daemon or adapter rejects new routes. Clients
   must show unavailability and must never fall back to privileged metadata
   operations or direct pushes.
3. To roll back clients, disable PR use and restore their previous versions.
   Keep the new daemon. Older binaries refuse schema 8. A full rollback requires
   a coordinated offline restore of matching data and policy, with explicit
   authorization and accounting for all intervening writes and revocations.
   Never just change the schema version.

The exclusive repository lock excludes SSH receives and maintenance. After
analysis, the service checks the version, both tips, current authorization,
session and job admission, quota and capacity. This fast-forward introduces
no objects or additional refs. The committed intent is the authorization
cutoff, like the last receive check. A later revocation cannot recall a
transaction already admitted. The intent blocks further mutations until the
service resolves the outcome. Native Git verifies the source and compares the
old target in one ref transaction. Git runs outside the SQL transaction.
Only observation of the intended target completes the merge.

After a lost response, retry the identical operation and key. If the operation
remains pending, check control storage and repository integrity and restart the
daemon under the existing maintenance procedure. Before serving requests it
observes outstanding targets under the lock. An unchanged target records
failure, any other unexpected value records an unknown outcome. Inspect the
correlated pull.merge audit entries, actual refs and reflogs before a new
confirmation. Recovery never repeats the update or undoes a subsequent push.
Investigate a failed lock or unreadable storage before restarting again.

Archive and soft delete retain discussion. The existing explicit permanent
purge removes proposals, events and receipts in the tombstone transaction.
Audit entries retain identifiers and observed ref evidence. SQLite deletion
is logical, with the same media and external snapshot limitations as repository
purge. There is no separate review deletion endpoint.
