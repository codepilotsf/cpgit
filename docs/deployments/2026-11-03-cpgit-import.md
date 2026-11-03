# First live cpgit copy, 3 November 2026

The owner subsequently chose to keep `cpgit` development on GitLab and use other
projects for ongoing CP Git testing. The copy below remains the verified initial
snapshot; see the early-development decision at the end of this record.

The owner selected `cpgit` in the repository question and directed the import to
proceed. This authorized a live copy while preserving GitLab and existing client
remotes. The repository is active at:

```text
ssh://git@git.codepilot.com:2222/repos/cbf31b3e-15b7-401c-8eb9-fc35779cc785.git
```

`Sean Schertell` has repository-admin membership using the approved personal SSH
key. The existing operator membership was retained. No service-admin role or new
credential was added to the personal identity. The default branch is `main`.

## Snapshot and verification

A fresh read-only mirror was fetched from `sean-schertell/cpgit` on GitLab, rather
than importing the development checkout's private checkpoint refs. Source preflight
measured 97 reachable objects, a largest blob of 63,499 bytes and a 142,982-byte
self-contained bundle. Both supported branches were selected, with no excluded
refs. Initial imported refs were:

| Branch | Object ID |
| --- | --- |
| `main` | `ef2a34ec67556875dbaf902c47b462678b7f2158` |
| `validate/droplet-rehearsal` | `b7a5b521c38a30cc63569a98cf7f34fd1a7edd53` |

The normal controlled staging/import API validated the bundle and published a
new repository. No existing repository, source configuration, executable hook or
old collaborator list was copied into its policy/storage. The immutable ID is
independent of the source display name and source manifest ID.

From the development host outside the droplet, using the enrolled personal key
and pinned server host identity:

- A fresh clone selected `main`; native full/strict fsck passed, and both supported
  ref object IDs matched the source snapshot exactly.
- A new empty verification commit was pushed to a unique disposable branch. Its
  object ID was observed remotely, and that branch was then removed. The original
  branch map remained exact. Both actual changes appear as confirmed `git.ref_update`
  events, audit IDs 261 and 267.
- A self-contained export passed native bundle verification and retained the
  complete original ref map and default branch.
- Service readiness remained healthy with no outstanding sessions and about
  18.1 GB free on the bounded data filesystem.

The [snapshot check report](2026-11-03-cpgit-import.json) records artifact checksums,
operation/export IDs and the disposable push details. The root-only import record
is `/etc/gitsvc/imports/cpgit-live-2026-11-03.json`.

## Delivery and ongoing use

The import record and related documentation are delivered as a normal fast-forward
commit to both GitLab `main` and this live repository's `main`, followed by another
ref-parity check. This advances the initial snapshot by the delivery commit; the
other imported branch is unchanged. No source history is rewritten or deleted.

The existing development checkout still has its original GitLab `origin`. The
live-copy push uses its explicit URL; no client remote or push URL is changed.
This is a one-time copy and delivery, with no background mirroring or automatic
dual push. Selecting a new primary, changing client remotes and importing other
repositories remain separate owner decisions. `codepilot/zia-mapper` remains
excluded.

## Early-development hosting decision

The owner chose GitLab as the development home for `cpgit` during early development.
The existing checkout's `origin` and `main` upstream already point there and were
left unchanged. Normal development delivery continues to GitLab only. The CP Git
copy is retained at the last verified delivery commit `af551711198f1b59ab74ee2cc71b0dce34bd8eb7`;
it will not receive ongoing development pushes or automatic synchronization.
The owner later selected [Gestalt Haus](2026-11-03-gestalt-haus-test.md) for ongoing
CP Git testing. No repository lifecycle, data, key or permission was changed by
this hosting decision.
