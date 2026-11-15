# Essentials design inheritance

Disposition: existing system preserved. This is an ordinary extension of the
owner-selected Familiar standard, with GitHub and Gitea as quality references.
There is no new visual world or approved durable system change. DESIGN.md and
`.impeccable/design.json` remain untouched.

## Evidence checked

Read PRODUCT.md, DESIGN.md, `.impeccable/surfaces/src-web-rs.md`,
`src/web_pages.rs`, `src/web.rs`, `web/style.css`, the existing design sidecar,
and this packet's `finish-review.md`, `notes.md` and `detector.json`.
Opened all six full-page captures: `status-1440.png`, `status-390.png`,
`status-1280.png`, `browse-1440.png`, `browse-390.png` and `browse-1280.png`.
They show the disposable local fixture described in notes.md, not production
inventory or health. The finish reviewer returned **ship**, with no material
fixes.

## Shipped additions compared with the incumbent

| Addition | Inherited rule or component | Shipped evidence |
| --- | --- | --- |
| Status and browsing shell | Neutral rail, white workspace, Action Blue links; existing desktop and mobile navigation | Both pages call the existing `shell`. Desktop captures retain the pale rail; 390px captures use the native navigation disclosure. Browsing keeps Repositories current; status selects Status. |
| Page and section hierarchy | System sans, headline/title/body/help/metadata roles; flat sections with fine dividers | Both pages use the existing heading and section patterns. The palette remains `--ink`, `--muted`, `--line`, `--ground`, `--rail` and `--blue`; no new color family or display face appears. |
| Readiness and capacity | Existing two-column details, compact metadata and conventional secondary actions | Status uses `.details` with a local 660px maximum matching the incumbent form width. Captures keep labels and values legible without stretching them across the full workspace. |
| Work needing attention and active sessions | Existing table overflow container, horizontal row rules, text-labeled semantic badges and ordinary action links | Status lists failed work before pending/running work, then sessions. The failed export uses the incumbent red failed badge. At 390px the table scrolls within its own container while controls wrap. |
| Clone address and branch selection | Existing pale monospace clone block, Copy URL control, filters and native select | Browsing presents the default branch, clone address and standard branch form before Files. The clone address stays inside the mobile workspace; actions remain visible. |
| File tree and recent commits | Existing 14px tables, 12px metadata/identifiers and pagination/actions | File entries and commit rows use standard dividers and compact labels. Commit identifiers use `.code`; the long history ends with the existing secondary Older commits action. |
| README and source preview | Existing type steps, rail fill, fine border, modest corners and bounded reading width | Local Markdown styles bound prose to 75ch, wrap words, give blockquotes a fine divider and scroll wide tables. Markdown h1 uses the existing 25px step; headings retain the existing 18px/16px steps below it. Source/preformatted content uses the existing monospace family at 13px with local 1.6 line height and contained scrolling. This is a content readability adaptation, not a new global type role. |
| Empty, limited and unsafe states | Existing textual empty states and information/caution notices | Source uses the existing helpers for no commits, oversized/binary files, bounded directory queries and unsafe storage. Status copy distinguishes accepted work from completion and repository exports from full-instance backups. Captures corroborate the populated/failure fixture; notes record the additional journey checks. |

The desktop shell retains its 204px rail and 32px workspace padding at the
captured 1440px and 1280px widths. The 390px view inherits the existing 820px
navigation breakpoint, 25px/20px workspace padding and stacked heading actions.
The existing 1120px adaptation remains intact. No shadows, illustration,
decorative animation or remote font dependency were introduced. Shared visible
focus and reduced-motion conditions remain in the stylesheet.

## Detector and inherited drift

The supplied detector packet records an advisory for a 24px Markdown heading.
Current `web/style.css` uses 25px for `.markdown h1`, matching DESIGN.md's
existing headline-small step. The retained advisory is historical evidence;
it does not justify adding a token or rewriting the design system.

The finish packet records pre-existing sidecar drift and missing local
seed-roll/QUALITY BAR evidence. These were not repaired or promoted into new
rules. The extension inherits the settled owner choice and reviewed incumbent
system; no seed, card, sidecar or global skill changes belong to this handoff.

## System summary

- Palette: white workspace, pale neutral rail, dark ink, muted metadata and blue actions, with existing labeled semantic state fills.
- Type: system sans at the incumbent 27/25/18/16/15/14/13/12px steps; monospace for exact values and read-only source.
- Action and Selection Rule: blue identifies links/actions/selection; state colors retain explicit text labels.
- Familiar Type Rule: use the established system sans and monospace roles; local content readability does not create a new display style.
- Flat Surface Rule: borders, spacing and pale fills provide hierarchy, without shadows or decoration.

Not canonized or repaired: inherited sidecar/seed/card evidence drift and the
historical detector advisory, because this scoped extension introduces no
durable design-system change.
