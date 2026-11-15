---
version: 1
slug: "src-web-rs"
primary_target: "src/web.rs"
related_targets: ["web"]
---

# Browser management

Operate surface for service administrators, repository administrators and regular
users. Primary target: src/web.rs and web/. The GUI uses existing identities and
current repository policy; first-run enrollment binds an email to an explicit
service identity. The public web process has no policy database or operator token.

## Direction contract

THESIS: Make repository access and lifecycle easy to inspect through familiar
developer-tool navigation, tables and forms; avoid decorative metaphors.

OWN-WORLD: Restrained neutral surfaces, a pale sidebar, white workspace, blue
selection and actions, readable system sans type, compact tabular metadata.

STORY: Sign in with an emailed code, find a repository, inspect access and state,
and perform an authorized management action with explicit operation feedback.

FIRST VIEWPORT: A left navigation rail, repository heading and create/import
actions, filters above a repository table, and a selected repository summary.
Selection reveals details without losing the list; small screens use a standard
navigation disclosure and stacked content. Consequential actions have explicit
confirmation pages. No decorative motion or entry animation.

FORM: Owner-selected Familiar standard, overriding the assigned seventh grounded
candidate; GitHub and Gitea set the craft bar. seed:82bbf316df4c9c09. Code-led.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
