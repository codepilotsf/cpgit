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
  product-image:
    rounded: '{rounded.control}'
    width: 100%
---

# Design System: cpgit public website

<!-- impeccable:design-map -->
Name: cpgit public website
Colors: primary: blue #245bd6; neutral: ink #1f2937; primary: blue-pale #edf3ff; primary: blue-deep #173c84; neutral: nav-ink #344257; neutral: muted #556274; neutral: line #dce2e9 (+2 more in the sidecar)
Fonts: -apple-system (display, headline, guide-title, title, body, label, button); ui-monospace (code)
Spacing: 2xs clamp(0.3333rem, 0.3155rem + 0.08938vw, 0.4048rem), xs clamp(0.5rem, 0.4563rem + 0.2186vw, 0.6749rem), sm clamp(0.75rem, 0.6563rem + 0.4688vw, 1.125rem) (+2 more in the frontmatter)
Radius: control 8px
North Star: "Familiar standard"
Rules:
- The Shared Identity Rule. Use inherited blue and cool neutrals.
- The Familiar Type Rule. Keep the shared system sans stack; reserve monospace for commands and exact values.
- The Flat Surface Rule. Use borders, pale fills and spacing for separation.
Don't:
- Don't apply this public fluid scale or navigation shell to the installed console.
- Don't canonize unused starter colors, shadows, admin forms or demo components.
- Don't treat the exploratory mockup as a measured pixel reference.
- Don't add a remote display font or a parallel component styling system.
Do:
- Do inherit the parent identity and scope this extension to website/.
- Do use shared defaults and supported Prewind utilities for layout.
- Do pair homepage workflows with relevant product screens and use small guide links after the explanation.
- Do preserve screenshot proportions, alternative text and the full-size link.
- Do retain native navigation, visible focus and reduced-motion behavior.
- Do keep code overflow local and commands readable without JavaScript.
Full: .impeccable/design-full.md (read a section when you need its detail)
