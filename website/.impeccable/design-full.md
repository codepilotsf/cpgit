---
name: cpgit public website
description: Public-site extension of cpgit’s familiar neutral and blue identity.
colors:
  blue: '#245bd6'
  blue-pale: '#edf3ff'
  blue-deep: '#173c84'
  ink: '#1f2937'
  nav-ink: '#344257'
  muted: '#556274'
  line: '#dce2e9'
  mist: '#f6f8fa'
  ground: white
typography:
  display:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(2rem, 1.4rem + 2vw, 3.25rem)
    fontWeight: 700
    lineHeight: 1.15
    letterSpacing: -0.035em
  headline:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(1.625rem, 1.2rem + 1.5vw, 2.25rem)
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: -0.025em
  guide-title:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(1.625rem, 1.2rem + 1.5vw, 2.25rem)
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: -0.035em
  title:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(1.375rem, 1.1rem + 1vw, 2rem)
    fontWeight: 600
    lineHeight: 1.15
  body:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(1rem, .95rem + .2vw, 1.125rem)
    fontWeight: 400
    lineHeight: 1.6
  label:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(.875rem, .85rem + .1vw, .9375rem)
    fontWeight: 400
    lineHeight: 1.6
  button:
    fontFamily: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif
    fontSize: clamp(1rem, .95rem + .2vw, 1.125rem)
    fontWeight: 600
    lineHeight: 1.3
  code:
    fontFamily: ui-monospace, monospace
    fontSize: 0.9em
    fontWeight: 400
    lineHeight: 1.6
rounded:
  control: 8px
spacing:
  2xs: clamp(0.3333rem, 0.3155rem + 0.08938vw, 0.4048rem)
  xs: clamp(0.5rem, 0.4563rem + 0.2186vw, 0.6749rem)
  sm: clamp(0.75rem, 0.6563rem + 0.4688vw, 1.125rem)
  md: clamp(1.125rem, 0.9374rem + 0.938vw, 1.875rem)
  lg: clamp(1.688rem, 1.328rem + 1.798vw, 3.126rem)
components:
  button-primary:
    backgroundColor: '{colors.blue}'
    textColor: '{colors.ground}'
    typography: '{typography.button}'
    rounded: '{rounded.control}'
    padding: clamp(0.5rem, 0.4563rem + 0.2186vw, 0.6749rem) clamp(1.125rem, 0.9374rem
      + 0.938vw, 1.875rem)
  button-secondary:
    backgroundColor: '{colors.mist}'
    textColor: '{colors.nav-ink}'
    typography: '{typography.button}'
    rounded: '{rounded.control}'
    padding: clamp(0.5rem, 0.4563rem + 0.2186vw, 0.6749rem) clamp(1.125rem, 0.9374rem
      + 0.938vw, 1.875rem)
  navigation:
    backgroundColor: rgb(255 255 255 / .8)
    textColor: '{colors.nav-ink}'
  docs-navigation:
    backgroundColor: '{colors.mist}'
    textColor: '{colors.nav-ink}'
    typography: '{typography.label}'
    rounded: '{rounded.control}'
    padding: '{spacing.sm}'
    width: 15rem
  command:
    backgroundColor: '{colors.mist}'
    textColor: '{colors.ink}'
    typography: '{typography.code}'
    rounded: '{rounded.control}'
    padding: '{spacing.sm}'
  capability-table:
    typography: '{typography.body}'
    width: 100%
  product-image:
    rounded: '{rounded.control}'
    width: 100%
---

# Design System: cpgit public website

## Overview

**Creative North Star: "Familiar standard"**

This scoped extension inherits the owner-selected Familiar standard identity from ../DESIGN.md. White surfaces, cool neutral text, fine rules, system sans and blue actions connect the public site to the installed console. It does not change the console’s compact type, navigation rail, controls or state colors.

The public site gives that identity more reading space and a fluid heading scale. Existing ItsyKit/Prewind defaults carry layout and controls. Genuine product imagery supplies evidence without introducing a decorative visual world.

**Key Characteristics:**

- Inherited neutral and blue identity.
- Fluid reading scale and restrained borders.
- Real product imagery and conventional document navigation.

## Colors

The frontmatter records colors actually used by public pages, the shell and command treatments, extracted from site/css/theme.css. It inherits the parent palette; Navigation Slate supplies the public shell’s supporting neutral step.

### Primary

- **Action Blue** (`blue`): links, installation actions and keyboard focus.
- **Pale and Deep Blue** (`blue-pale`, `blue-deep`): inline code backgrounds and text.

### Neutral

- **Reading Ink** (`ink`): headings and body text.
- **Navigation Slate** (`nav-ink`): navigation and secondary controls.
- **Muted Slate** (`muted`): captions, preview status and supporting text.
- **Fine Divider** (`line`): screenshot, table, header and footer boundaries.
- **Cool Mist** (`mist`): commands, secondary controls and table row headings.
- **Workspace White** (`ground`): page and mobile navigation surfaces.

**The Shared Identity Rule.** Use inherited blue and cool neutrals. Unused starter colors do not become public-site tokens merely because theme.css defines them.

## Typography

**Heading and Body Font:** the inherited system sans stack in the frontmatter, with no font download. **Mono Font:** the `code` stack for commands and exact values.

### Hierarchy

- **Display:** `display` is the homepage’s bold h1, with a broader fluid range than the console’s heading.
- **Headline:** `headline` is h2. Documentation h1 uses the `display` size and tracking with semibold weight. The incumbent `guide-title` token is retained; the current docs layout does not use it.
- **Title:** `title` is h3. The wordmark uses this size with bold weight and inherited body leading.
- **Body:** `body` is the reading default. Paragraphs and lists use a (70ch) maximum, with direct main-container introductory paragraphs at (58ch).
- **Label:** `label` is captions, supporting copy and footer text, in sentence case.
- **Button:** `button` is semibold with tighter leading.
- **Code:** `code` is relative to its context. Inline values wrap; preformatted commands scroll inside their own block.

**The Familiar Type Rule.** Keep the shared system sans stack; reserve monospace for commands and exact values.

## Layout

The centered public container has a (1360px) maximum and fluid `lg` horizontal padding. The global container rule caps it to available width, including below the utility’s (360px) preferred minimum. The shell fills the viewport vertically; its main content grows to keep the footer at the bottom on short pages.

The homepage uses a centered introduction, genuine full-width console image, open numbered steps and a capability table. Steps stack below (768px). Documentation uses a (70ch) article beside grouped navigation; the article can shrink without forcing the page wider than the viewport. Tables wrap within the viewport; command blocks retain local horizontal overflow.

The existing fluid scale assigns `xs` to small gaps and table cells, `sm` to body rhythm and command padding, `md` to action groups and list indentation, and `lg` to section separation and container gutters. The `2xs` step separates list items. This is a fluid rhythm, not a new fixed grid.

The header stays at the top of the viewport with stacking level (50), above scrolling content. Brand, Docs and the GitHub icon remain visible at every width. The footer wraps naturally.

From (768px), documentation has a fixed-width (15rem / 240px) sidebar, an `lg` gap and a flexible article. The sidebar sticks at (6rem), scrolls independently within (100dvh − 7rem), and uses `sm` padding. Below (768px), an in-flow native Documentation disclosure above the article contains the same grouped navigation. Current-page h2 chapters appear beneath the active guide; h2 and h3 anchors leave a (6rem) scroll margin below the header.

## Elevation & Depth

Public content is flat, separated by borders, pale fills and whitespace. The sticky header has white fill at (.8) opacity and a (16px) backdrop blur. Documentation navigation uses a pale fill and fine border; the mobile disclosure stays in the document flow without a backdrop. Neither introduces a content-surface shadow.

**The Flat Surface Rule.** Use borders, pale fills and spacing for separation. Public content adds no surface shadows.

Native same-origin navigation fades the main content over (240ms, ease), leaving the header steady. This fade respects reduced motion. The native documentation disclosure has no custom entry animation. These inherited website navigation behaviors leave the installed console’s motion rules unchanged.

## Shapes

Modest `control` corners apply to public buttons, code blocks, inline code and the screenshot. Surface rules are (1px). The table uses horizontal separators and pale row-heading cells. Documentation sidebar and disclosure use the same modest corners as controls.

## Components

### Buttons

Primary links use Action Blue and white text; secondary download/checksum and copy controls use Cool Mist with Navigation Slate and a fine border. Both use `control` corners, `xs` vertical and `md` horizontal padding, and a (3rem) minimum height. Hover applies brightness (.95). Keyboard focus uses an Action Blue (2px) outline offset by (4px). Existing disabled controls dim to (.55).

### Navigation

The sticky translucent header uses a fine bottom rule and contains only the bold home wordmark, Docs text link and an accessible GitHub SVG icon button. The icon is (24px) within the shared bordered control, with `xs` horizontal padding and a (3rem) minimum height. This inventory is shared by desktop and mobile. No client router intercepts links.

### Documentation navigation

Grouped links use `label` type, semibold group names and `xs` link padding. Hover uses Fine Divider; the active guide uses Pale Blue, Deep Blue text and semibold weight with `aria-current="page"`. JavaScript adds the current article’s h2 chapter links beneath that guide and brings the current guide into the sidebar viewport. Native page links and the mobile details/summary disclosure work without JavaScript; current-page marking and chapter insertion are enhancements. Chapter links use Muted Slate and an indented list. The native summary retains its marker and keyboard behavior.

### Product image

The real console capture keeps its original (1280 × 800) proportions, a fine border and modest corners. A muted caption identifies example data; the image links to its original file. The internal console UI belongs to the parent system, not this extension’s component catalog.

### Capability table

The two-column table pairs semibold pale row headings with descriptive text. Cells use `xs` padding and fine bottom rules. On narrow screens the same columns remain and text wraps.

### Commands and copy controls

Pale monospace command blocks use `sm` padding and modest corners. Separate secondary controls copy their text. A polite live status reports success or manual fallback; commands remain readable and selectable without JavaScript.

## Do's and Don'ts

### Do:

- Do inherit the parent identity and scope this extension to website/.
- Do use shared defaults and supported Prewind utilities for layout.
- Do preserve screenshot proportions, alternative text and the full-size link.
- Do retain native navigation, visible focus and reduced-motion behavior.
- Do keep code overflow local and commands readable without JavaScript.

### Don't:

- Don't apply this public fluid scale or navigation shell to the installed console.
- Don't canonize unused starter colors, shadows, admin forms or demo components.
- Don't treat the exploratory mockup as a measured pixel reference.
- Don't add a remote display font or a parallel component styling system.
