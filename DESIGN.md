---
name: cpgit
description: Familiar, restrained browser management for private Git.
colors:
  ink: '#1f2937'
  muted: '#556274'
  line: '#dce2e9'
  ground: '#fff'
  rail: '#f6f8fa'
  blue: '#245bd6'
  selected: '#edf3ff'
  danger: '#b52a26'
  button-hover: '#eff3f7'
  blue-hover: '#194bb9'
  danger-line: '#d9aaa8'
  danger-hover: '#fff0ef'
  input-line: '#b8c3d1'
  focus: '#4478e5'
  nav-hover: '#e9edf2'
  nav-selected: '#e5ecf7'
  nav-current-ink: '#173c84'
  badge-neutral: '#edf0f4'
  badge-neutral-ink: '#4b5768'
  badge-success: '#e6f2e9'
  badge-success-ink: '#25603c'
  badge-warning: '#fff0d4'
  badge-warning-ink: '#78551a'
  badge-danger: '#fae8e6'
  badge-danger-ink: '#922e29'
  notice: '#f0f5ff'
  notice-line: '#c9d9f8'
  notice-ink: '#244471'
  warning: '#fff7e6'
  warning-line: '#e5d1a2'
  warning-ink: '#715322'
  danger-note: '#fff1ef'
  danger-note-line: '#e7b9b5'
  danger-note-ink: '#8e332d'
typography:
  headline:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 27px
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: -0.025em
  headline-small:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 25px
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: -0.025em
  title:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 18px
    fontWeight: 700
    lineHeight: 1.3
  subtitle:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 16px
    fontWeight: 700
    lineHeight: 1.5
  body:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 15px
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 14px
    fontWeight: 550
    lineHeight: 1.5
  button:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 15px
    fontWeight: 550
    lineHeight: 1.4
  help:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.5
  metadata:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.5
  code:
    fontFamily: ui-monospace, monospace
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.5
  table:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: 14px
    fontWeight: 400
    lineHeight: 1.5
rounded:
  badge: 4px
  field: 5px
  control: 6px
  panel: 8px
spacing:
  compact: 8px
  inline: 9px
  field: 12px
  body: 16px
  form: 18px
  panel: 22px
  section: 26px
  workspace: 32px
components:
  button-primary:
    backgroundColor: '{colors.blue}'
    textColor: '{colors.ground}'
    typography: '{typography.button}'
    rounded: '{rounded.control}'
    padding: 9px 14px
  button-primary-hover:
    backgroundColor: '{colors.blue-hover}'
  button-secondary:
    backgroundColor: '{colors.ground}'
    textColor: '{colors.ink}'
    typography: '{typography.button}'
    rounded: '{rounded.control}'
    padding: 9px 14px
  button-secondary-hover:
    backgroundColor: '{colors.button-hover}'
  button-danger:
    backgroundColor: '{colors.ground}'
    textColor: '{colors.danger}'
    typography: '{typography.button}'
    rounded: '{rounded.control}'
    padding: 9px 14px
  button-danger-hover:
    backgroundColor: '{colors.danger-hover}'
  input:
    backgroundColor: '{colors.ground}'
    textColor: '{colors.ink}'
    rounded: '{rounded.field}'
    padding: 10px 12px
  navigation:
    backgroundColor: '{colors.rail}'
    textColor: '{colors.ink}'
    rounded: '{rounded.field}'
    padding: 11px 13px
  badge:
    backgroundColor: '{colors.badge-neutral}'
    textColor: '{colors.badge-neutral-ink}'
    typography: '{typography.metadata}'
    rounded: '{rounded.badge}'
    padding: 3px 8px
  panel:
    backgroundColor: '{colors.ground}'
    rounded: '{rounded.panel}'
    padding: 22px
  repository-table:
    typography: '{typography.table}'
    width: 100%
  clone-url:
    backgroundColor: '{colors.rail}'
    textColor: '{colors.ink}'
    typography: '{typography.code}'
    rounded: '{rounded.field}'
    padding: 12px
  source-code:
    backgroundColor: '{colors.rail}'
    textColor: '{colors.ink}'
    typography: '{typography.code}'
    rounded: '{rounded.control}'
  diff-line-added:
    backgroundColor: '{colors.badge-success}'
    textColor: '{colors.badge-success-ink}'
  diff-line-deleted:
    backgroundColor: '{colors.badge-danger}'
    textColor: '{colors.badge-danger-ink}'
  notice:
    backgroundColor: '{colors.notice}'
    textColor: '{colors.notice-ink}'
    rounded: '{rounded.control}'
    padding: 16px 18px
  notice-danger:
    backgroundColor: '{colors.danger-note}'
    textColor: '{colors.danger-note-ink}'
    rounded: '{rounded.control}'
    padding: 16px 18px
---

# Design System: cpgit

## Overview

**Creative North Star: "Familiar standard"**

Familiar standard is the owner-selected direction: a pale navigation rail, a white workspace, readable tables and conventional forms. GitHub and Gitea set the quality reference; their broader feature scope does not define this interface.

The system uses neutral system fonts, compact metadata and blue actions to make access, repository state and the next management step easy to inspect. Borders and restrained state fills establish hierarchy. Imagery, decorative metaphors and entry animations have no role in the approved direction.

**Key Characteristics:**

- Neutral rail and white workspace.
- Readable tables with adjacent repository details.
- Blue actions and explicit, text-labeled status.
- Conventional forms and deliberate confirmation pages.

## Colors

The palette uses cool neutrals and a clear blue accent, with semantic green, amber and red reserved for states and consequences. Frontmatter values are normative and extracted from `web/style.css`.

### Primary

- **Action Blue** (`blue`, `blue-hover`): links, primary actions and their hover treatment.
- **Selection Blue** (`selected`, `nav-selected`, `nav-current-ink`): selected repository rows and the current navigation destination.
- **Focus Blue** (`focus`): the visible keyboard outline.

### Secondary

- **Success Green** (`badge-success`, `badge-success-ink`): active repositories and completed operations.
- **Caution Amber** (`badge-warning`, `badge-warning-ink`, `warning`, `warning-line`, `warning-ink`): archived, pending and running states, plus caution notices.
- **Consequence Red** (`danger`, `danger-line`, `danger-hover`, `badge-danger`, `badge-danger-ink`, `danger-note`, `danger-note-line`, `danger-note-ink`): destructive controls, failed or removed states, and irreversible-action notices.
- **Information Blue** (`notice`, `notice-line`, `notice-ink`): explanatory operation and policy notices.

### Neutral

- **Workspace White** (`ground`): the page, controls and panels.
- **Rail Mist** (`rail`): the navigation rail, clone URL block and preformatted content.
- **Reading Ink** (`ink`): headings and primary text; **Muted Slate** (`muted`): explanatory text and metadata.
- **Fine Divider** (`line`) and **Field Stroke** (`input-line`): surface boundaries and input outlines.
- **Quiet Hover** (`button-hover`, `nav-hover`): secondary control and navigation feedback.
- **Neutral Status** (`badge-neutral`, `badge-neutral-ink`): states without a specific semantic treatment.

**The Action and Selection Rule.** Use blue for links, primary actions and selection; preserve distinct green, amber and red status treatments with visible text labels.

## Typography

**Heading and Body Font:** the system sans stack in the frontmatter. The owner explicitly selected neutral system fonts for this utilitarian management interface.

**Mono Font:** the frontmatter `code` stack, for values users copy or compare exactly.

### Hierarchy

- **Headline:** the `headline` role for page titles; `headline-small` on small screens and sign-in pages.
- **Title and subtitle:** `title` for section headings and panel titles; `subtitle` for smaller headings.
- **Body:** `body` for explanatory copy. Section copy is limited to (70ch); notices to (75ch).
- **Label and button:** `label` for form labels; `button` for standard actions. Tables use (14px) text with tabular numerals; repository links use weight (650).
- **Help and metadata:** `help` for supporting explanations and details; `metadata` for badges, table sublabels and footer notes. Table headings use weight (550).
- **Code:** `code` for clone URLs, identifiers and preformatted content. Long values wrap instead of widening the page.

**The Familiar Type Rule.** Use the approved system sans stack for headings, body and controls; use monospace for clone URLs, fingerprints and identifiers.

## Layout

The desktop shell uses a (204px) navigation rail and a flexible workspace. The top bar is at least (65px) high; workspace padding is (32px), with a centered maximum content width of (1600px). Navigation and identity occupy the rail; identity sits at its bottom.

The repository list places a flexible table beside a (300px) summary with a (26px) gap. At widths up to (1120px), the rail becomes (180px), workspace padding becomes (26px), and the summary becomes (270px) with an (18px) gap. Page heading actions stack beneath the title at this breakpoint.

At widths up to (820px), replace the rail with a native navigation disclosure, stack list and summary, and use workspace padding of (25px 20px). Filters wrap, actions remain available, and secondary top-bar text is hidden. Tables retain a horizontal overflow container; wide audit tables retain a (600px) minimum width. A selected repository link scrolls the mobile summary into view.

Forms use a maximum width of (660px), an (18px) row gap and a (7px) label-to-field gap. Sections begin after (32px), with a fine divider and (26px) top padding. The spacing is compact and pragmatic rather than a rigid single-unit grid. Sign-in uses a centered, narrow (450px) container.

## Elevation & Depth

No shadows are used. The navigation rail and code blocks use pale tonal fills; panels and notices use fine borders. Selected rows and current navigation use separate pale blue fills. Keyboard focus is a (3px) outline with a (3px) offset, not an elevation effect.

**The Flat Surface Rule.** Separate surfaces with borders, spacing and pale fills. Do not add shadows to the established system.

## Shapes

Use modest rounded rectangles: `badge` corners for status, `field` corners for inputs and navigation items, `control` corners for buttons and notices, and `panel` corners for panels and empty states. Surface and field borders are (1px). Tables use horizontal rules rather than boxed cells or rounded row cards.

## Components

### Buttons

Primary actions use Action Blue with white text. Secondary actions are white with a fine border; destructive actions are white with Consequence Red text and a red border. Standard padding is (9px 14px). Hover changes the fill; disabled buttons use opacity (.55) and a waiting cursor. Keep the shared visible focus outline.

Color transitions last (120ms) with `ease-out` only when reduced motion is not requested. Selected-row background transitions last (150ms) under the same condition. There is no decorative motion.

### Status badges

Compact, text-labeled rectangles group active/completed as success, archived/pending/running as caution, and deleted/failed/error/purged as consequence. Unknown states retain the neutral treatment. Badges describe state; they are not action buttons.

### Panels and empty states

Panels use white, a fine border, panel corners and (22px) padding. Detail labels and values form a two-column grid. Empty states use the same border and corners, centered text, and (44px 20px) padding; explanatory copy is limited to (54ch). Empty states stay textual and actionable without illustration.

### Inputs and fields

Use white fields, the Field Stroke border, field corners and (10px 12px) padding. Labels remain visible above fields. Supporting help follows the field; textareas resize vertically and begin at (115px) minimum height. Native selects and (18px) checkboxes preserve familiar browser behavior. Repository search and state use aligned (42px) controls with labels above, a (16px) horizontal gap, and a stacked layout below (540px). Apply changes in place while preserving input focus; show request/empty/error feedback near the filters. Error feedback uses a labeled notice, with native required-field validation retained.

### Navigation

Service admins use the desktop navigation rail with (11px 13px) item padding and (14px) text. Current links have `aria-current="page"`, a pale selected fill and weight (650). Hover uses Quiet Hover. On small screens, native details/summary exposes the administrative links and sign-out control. The skip link becomes visible when focused.

Members have a full-width repository list and a compact header. The cpgit
wordmark returns to Repositories. A native disclosure under the user's name
contains **My SSH keys** and **Sign out** on desktop and mobile.

### Repository table and summary

Table headers use muted compact labels. Body rows have generous vertical padding of (17px), reduced to (15px) at narrower widths, with horizontal separators. Repository names lead, clone names follow in smaller muted text, and measured storage uses tabular numerals. Selection highlights the whole row and reveals a bordered summary. The summary keeps the clone URL in a pale monospace block with a Copy URL action; copy feedback updates the button text.

### Repository browsing

Repository sections share **Code**, **Commits** and **Settings** tabs
(**Details** for readers and writers) with an
underline current destination and the selected branch preserved across tabs.
Repository pages use one compact heading with state and access, a slim branch
toolbar, and the copyable SSH clone URL only at the repository root. Root
listings omit a root-only breadcrumb; nested directories and files keep an
accessible breadcrumb trail. The latest-commit bar joins directly to compact
folder-first file rows with 16px inline SVG icons, with pagination help only
when another page exists. A single file omits the latest-commit bar. READMEs use
a compact header with escaped Raw and Copy controls together, followed quickly
by rendered Markdown; text files use line-numbered monospace source. Long paths,
names and metadata wrap, and escaped copy contents preserve the exact text.
Native collapsible unified diffs keep their disclosure marker aligned with the
filename and use pale green/red line tints. No new fonts, images or remote
assets are introduced.

### Notices and confirmations

Information, caution and consequence notices pair a pale fill, matching border and darker text. Notices explain the consequence in ordinary sentences. Consequential actions use a dedicated page; permanent purge includes a visible exact-name label, an input and a destructive submit control. Progress is explicit text: imports report upload progress, and pending operation pages refresh every five seconds while describing the work as pending.

## Do's and Don'ts

### Do:

- Do retain visible labels, keyboard focus and text-labeled status.
- Do keep repository metadata compact and wrap long clone URLs and identifiers.
- Do use the navigation disclosure and stacked summary on small screens.
- Do present consequential actions on explicit confirmation pages with a clear cancel action.

### Don't:

- Don't add decorative imagery, visual metaphors or entry animation.
- Don't introduce a new display face or remote font dependency into the approved system-font direction.
- Don't use color alone to communicate operation or repository state.
- Don't present accepted or pending work as completed.
