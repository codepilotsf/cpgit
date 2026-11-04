# Named clone URLs and Hub editing, 4 November 2026

The owner explicitly authorized applying the prepared Git-host upgrade, sharing
SSH port 22 with administration, and deploying Hub. The upgrade completed at
00:18 UTC on `git.codepilot.com` (`64.23.175.187`) and Hub (`134.199.238.78`).
The [machine-readable evidence](2026-11-04-friendly-urls.json) contains the
versions, original refs, resource observations and actual audit records.

All three active repositories now advertise these addresses:

| Repository | Clone URL |
| --- | --- |
| cpgit | `ssh://git@git.codepilot.com/cpgit.git` |
| Gestalt Haus test | `ssh://git@git.codepilot.com/gestalt-haus-test.git` |
| Hub integration verification 2026-11-03 | `ssh://git@git.codepilot.com/hub-integration-verification-2026-11-03.git` |

Equivalent shorthand is `git@git.codepilot.com:cpgit.git`. Port 22 presents the
existing host SSH identity; the retained port-2222 listener has its own original
identity. Both public host keys were verified over trusted operator SSH and
pinned for the checks. No host key, DNS record or existing client remote changed.

In Hub, open a repository and select **Edit repository**. The Hub owner and
current enabled repository admins can change **Repository name** and **Clone URL
name**. Display-only changes retain the URL. Changing a clone name retires the
previous named address and permanently reserves it to the original repository;
that repository can explicitly select its own retired name again. Existing
`ssh://git@git.codepilot.com:2222/repos/UUID.git` addresses continue to work.

## Delivered versions

- CP Git [MR !1](https://gitlab.codepilot.com/sean-schertell/cpgit/-/merge_requests/1)
  merged as `f9eb4db36aae2356a5c6566deefe75b88db0aa02`, containing final implementation
  `41388a5a001eeac57899903f2f65c27ed6c49251` and its friendly-route predecessor.
  Installed release binary SHA-256:
  `c3a9b380aaea1cf53f255bfc2d7210cf34bb3fcf9eab97d936fc00357536828c`.
  The root-owned bridge was upgraded with the reviewed PATCH whitelist.
- Hub [MR !152](https://gitlab.codepilot.com/sean-schertell/codepilot-hub/-/merge_requests/152)
  merged and deployed as `ea8d8289ec8ce5d8f1a2bba5b882086c004fd6ec` (implementation
  `639841090902bc3d22905a325dceeb18bd837db7`). The active production web container
  is `codepilot_hub-production-web-production-ea8d8289ec8ce5d8f1a2bba5b882086c004fd6ec`.
  Its image manifest digest is
  `sha256:790756566df98c5f524d70351150ceb151200c9c8ef34dd111beb603065b1ba8`.

Git sessions and pending operations were drained before stopping the Git units.
Startup migrated policy schema 1 through 2 to 3, assigning names while retaining
immutable UUID storage, keys, ACLs and refs. The port-22 endpoint was verified
before setting `public_ssh_port=22`. Management remains authenticated and
Unix-socket-only; the operator token never left the Git host.

Hub's normal build produced the immutable image. Kamal's subsequent registry
tunnel conflicted with a pre-existing remote registry on port 5555. That registry
was preserved: the built image was transferred with `docker save`/`docker load`,
then `kamal app boot -d production --version ea8d8289ec8ce5d8f1a2bba5b882086c004fd6ec`
completed the locked, health-checked boot, proxy switch and old-container drain.
The metadata migration is present and public HTTPS `/up` returns 200.

## SSH and resource boundary

The existing host SSH configuration was preserved, with the Git-only Match block
appended at the end. Native `sshd -t` and full before/after effective comparisons
for `root` and `cpgit-bridge` pass. Fresh administrative SSH to the Git host works,
and the deployed Hub's management bridge works over that same host listener.
The separate `codepilot.com` host (`5.78.71.151`) was not modified. A login probe
there stopped at host-key verification because this workspace has no trusted key
for that hostname; this report does not claim a successful login there.

Git UID 994 uses the dedicated `cpgit-sshd` PAM service with a required
`pam_systemd.so class=background` session. The daemon, legacy listener and
shared-listener Git session scopes share `user-994.slice`, with observed limits
of 640 MiB memory, one CPU and 256 tasks. Git-unit child limits remain 384 MiB and
448 MiB. Persistent unit/drop-in configuration and Git lingering preserve the
budget across login/logout. The distribution's default task limit needed an
explicit later slice drop-in; see [the runbook](../operations.md#current-droplet-session-boundary).

Actual upload-pack workers were observed in bounded Git session scopes, including
`/user.slice/user-994.slice/session-364.scope`. Logout left readiness true with
zero sessions. Final memory events showed no limit hits or OOMs. The Git units
are active/enabled, and the existing bounded 20 GiB filesystem remains confirmed.
Git cannot read policy or write config/binaries/hooks; the lookup identity cannot
read repository storage or the token. External command, PTY, SFTP, forwarding
and no-key connections were denied.

## Live behavior and preservation

External named port-22 and legacy UUID port-2222 reads match the original refs for
all three active repositories. A fresh Gestalt Haus mirror clone and native
`git fsck --full --strict` pass. A new disposable commit was pushed to
`refs/heads/verify/friendly-urls-20261104-e4b598be`, observed remotely, then the
disposable branch was removed. Audit events **399** and **405** confirm those
actual ref updates. Original final refs match the recorded pre-upgrade maps.

The deployed Hub's actual `Cpgit::RepositoryEditor` and SSH management transport
renamed Gestalt Haus to `gestalt-haus-test-verify-20261104-e4b598be`. Native SSH
accepted that address with the same refs and rejected the previous named route.
A fresh-version editor request then restored `gestalt-haus-test`; its refs still
match and the temporary name is retired/reserved. Completed repository-update
audits are **411** and **415**. No production session, OTP, user, key or credential
was created for verification.

The cpgit snapshot remains at `af551711198f1b59ab74ee2cc71b0dce34bd8eb7`, with its
existing validation ref preserved. Development delivery remains on GitLab only.
The excluded rehearsal error record remains `error` with an all-access barrier;
the generic schema migration assigned its metadata a name, but no excluded source
was accessed or reimported. No imports, website deployment, mirroring, source-data
migration, purges, releases or existing-client remote changes occurred.

Before deployment, the final CP Git `mise exec -- bash scripts/check` and release
build passed. Hub's final Rails suite passed 1,896 cases / 12,740 assertions;
the local authenticated browser edit journey passed at desktop/mobile sizes.
Bridge tests, worker tests, lint and dependency/security checks passed, and the
independent permissions/data review reported no material findings.

No reboot, live OOM/ENOSPC/failure injection, or new live reader/revocation/
lifecycle scenarios were run during this upgrade. The final disposable suite
covers those policy behaviors; earlier dedicated-listener target evidence remains
separate. No production browser login was fabricated or OTP sent: live Hub
evidence is its deployed service/bridge workflow and health check.

## Retained state and rollback

The root-only intent/result and previous binary/config/bridge/SSH snapshots are
under `/etc/gitsvc/deployments/friendly-urls-20261104/`; `state.json` is complete.
For listener rollback, retain the schema-compatible binary and policy, restore
the saved SSH configuration only after checking for concurrent edits, validate
it and reload host SSH. Set the advertised port back to 2222 and verify legacy
access before withdrawing shared Git access. Keep the worker boundary intact
until all shared Git sessions have ended; preserve administrative SSH throughout.

Older binaries reject schema 3. Do not roll back by deleting routes, changing
migration versions or restoring an obsolete policy database. A Hub rollback does
not reverse clone-name edits; verify canonical URLs remain usable. Preserve keys,
host identity, audit, refs and repository bytes. Never rerun the disposable
installer or failure tests on this activated service.
