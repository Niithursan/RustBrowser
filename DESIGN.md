---
name: Rust Browser
description: Quiet, exact browser chrome for Windows that reports state honestly and leaves the page the room.
colors:
  graphite-strip: "#131518"
  graphite-surface: "#1E2228"
  graphite-panel: "#191C21"
  graphite-card: "#272C34"
  graphite-field: "#15181C"
  instrument-white: "#E9ECEF"
  dial-grey: "#9AA5B1"
  hairline: "#3A414B"
  field-hairline: "#656E79"
  disabled-grey: "#5E6772"
  warning-coral: "#FF9B8F"
  signal-amber: "#F2C94C"
  on-signal: "#1E2228"
  black-surface: "#000000"
  black-hairline: "#333333"
  black-field-hairline: "#6B6B6B"
  slate-strip: "#141C23"
  slate-surface: "#1F2A33"
  slate-panel: "#1A232B"
  slate-card: "#2A3742"
  slate-field: "#162028"
  slate-hairline: "#3D4D5A"
  slate-field-hairline: "#677581"
  harbour-blue: "#7CC4E4"
  plum-strip: "#1B1420"
  plum-surface: "#2A2130"
  plum-panel: "#231B29"
  plum-card: "#382C40"
  plum-field: "#1E1724"
  plum-hairline: "#4C3D56"
  plum-field-hairline: "#706D80"
  lilac: "#E3B5FF"
  cobalt: "#2446B8"
  paper-strip: "#D9DEE3"
  paper-surface: "#EEF0F2"
  paper-panel: "#F8F9FA"
  paper-card: "#E2E6EA"
  paper-field: "#FFFFFF"
  ink: "#1B2430"
  ink-secondary: "#4A5563"
  paper-hairline: "#A7B0BA"
  paper-field-hairline: "#808A95"
  paper-disabled: "#9BA4AE"
  warning-crimson: "#A3192A"
  caption-close: "#C42B1C"
  caption-close-pressed: "#A82014"
  on-caption-close: "#FFFFFF"
typography:
  clock:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "clamp(64px, 9vw, 104px)"
    fontWeight: 600
    lineHeight: 1
    letterSpacing: "-0.04em"
    fontFeature: "\"tnum\""
  headline:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "28px"
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: "-0.01em"
  title:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "19px"
    fontWeight: 600
    lineHeight: 1.3
  headline-column:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "22px"
    fontWeight: 600
    lineHeight: 1.15
  subtitle:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "15px"
    fontWeight: 600
    lineHeight: 1.3
  dropdown-heading:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "14px"
    fontWeight: 600
    lineHeight: 1.3
  search-field:
    fontFamily: "'Segoe UI Variable Text', 'Segoe UI', sans-serif"
    fontSize: "17px"
    fontWeight: 400
  address-origin:
    fontFamily: "'Segoe UI Variable Display', 'Segoe UI', sans-serif"
    fontSize: "15.5px"
    fontWeight: 600
    letterSpacing: "-0.005em"
  address:
    fontFamily: "'Segoe UI Variable Text', 'Segoe UI', sans-serif"
    fontSize: "15px"
    fontWeight: 400
  body:
    fontFamily: "'Segoe UI Variable Text', 'Segoe UI', sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.4
  label:
    fontFamily: "'Segoe UI Variable Text', 'Segoe UI', sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.4
rounded:
  xs: "4px"
  sm: "6px"
  md: "8px"
  lg: "10px"
  pill-28: "14px"
  pill-30: "15px"
  pill-32: "16px"
  pill-34: "17px"
  location: "18px"
  pill-22: "11px"
  pill-40: "20px"
  pill-52: "26px"
  tile-hover: "12px"
  suggestions: "12px"
  tile: "14px"
spacing:
  hair: "2px"
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  xxl: "32px"
components:
  button:
    backgroundColor: "{colors.graphite-card}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "32px"
  button-main:
    backgroundColor: "{colors.instrument-white}"
    textColor: "{colors.graphite-surface}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "32px"
  button-main-hover:
    backgroundColor: "{colors.dial-grey}"
    textColor: "{colors.graphite-surface}"
  button-quiet:
    backgroundColor: "transparent"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "32px"
  nav-icon-button:
    backgroundColor: "transparent"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.pill-34}"
    size: "34px"
  input:
    backgroundColor: "{colors.graphite-field}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "32px"
  location-line:
    backgroundColor: "{colors.graphite-field}"
    textColor: "{colors.instrument-white}"
    typography: "{typography.address}"
    rounded: "{rounded.location}"
    height: "36px"
  security-badge:
    backgroundColor: "rgba(233,236,239,.07)"
    textColor: "{colors.instrument-white}"
    typography: "{typography.label}"
    rounded: "{rounded.pill-28}"
    padding: "0 12px 0 8px"
    height: "28px"
  security-lock:
    backgroundColor: "transparent"
    textColor: "{colors.dial-grey}"
    rounded: "{rounded.pill-28}"
    size: "28px"
  location-icon-button:
    backgroundColor: "transparent"
    textColor: "{colors.dial-grey}"
    rounded: "{rounded.pill-30}"
    size: "30px"
  suggestions:
    backgroundColor: "{colors.graphite-panel}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.suggestions}"
    padding: "6px"
  suggestion-row:
    backgroundColor: "transparent"
    textColor: "{colors.instrument-white}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "0 10px"
    height: "36px"
  tab:
    backgroundColor: "transparent"
    textColor: "{colors.dial-grey}"
    typography: "{typography.body}"
    rounded: "10px 10px 0 0"
    padding: "0 4px 0 12px"
    height: "36px"
  tab-active:
    backgroundColor: "{colors.graphite-surface}"
    textColor: "{colors.instrument-white}"
    rounded: "10px 10px 0 0"
    height: "36px"
  caption-button:
    backgroundColor: "transparent"
    textColor: "{colors.dial-grey}"
    width: "46px"
    height: "36px"
  caption-button-close-hover:
    backgroundColor: "{colors.caption-close}"
    textColor: "{colors.on-caption-close}"
  dropdown:
    backgroundColor: "{colors.graphite-panel}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.lg}"
    padding: "8px"
  newtab-search:
    backgroundColor: "{colors.graphite-field}"
    textColor: "{colors.instrument-white}"
    typography: "{typography.search-field}"
    rounded: "{rounded.pill-52}"
    padding: "0 60px 0 22px"
    height: "52px"
  newtab-search-submit:
    backgroundColor: "{colors.graphite-card}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.pill-40}"
    size: "40px"
  site-tile:
    backgroundColor: "{colors.graphite-card}"
    textColor: "{colors.instrument-white}"
    rounded: "{rounded.tile}"
    size: "56px"
  site-tile-remove:
    backgroundColor: "{colors.graphite-panel}"
    textColor: "{colors.dial-grey}"
    rounded: "{rounded.pill-22}"
    size: "22px"
  recent-card:
    backgroundColor: "{colors.graphite-panel}"
    textColor: "{colors.instrument-white}"
    typography: "{typography.body}"
    rounded: "{rounded.lg}"
    padding: "14px"
  private-label:
    backgroundColor: "{colors.signal-amber}"
    textColor: "{colors.on-signal}"
    typography: "{typography.label}"
    rounded: "{rounded.xs}"
    padding: "2px 8px"
---

# Design System: Rust Browser

## Overview

**Creative North Star: "The Instrument Panel"**

Rust Browser's chrome is an instrument panel for the web: a row of precise, legible
controls whose job is to report state honestly and get out of the way. Every reading
means something. An encrypted page, the normal case, shows only a quiet lock; the
connection badge speaks up in plain words when there is something to read (*Not
encrypted*, *Not connected*, *Browser page*); the shield appears only once an extension
can block requests and shows a number only when it is counting; the loading bar moves
only while a page loads. Nothing on the panel is decoration, and nothing
pretends to know more than it does.

The panel is graphite and restrained: four stacked tonal layers (tab strip, toolbar,
panel, card) separated by hairlines rather than shadows, one typeface family from
Windows itself, and a single **signal** colour per theme that marks what is active,
focused or in progress. The address line is the one bold element; it carries the
site's origin in a heavier display cut so the user always knows where they are. All
else stays quiet so the website, not the browser, is the picture.

The panel has its own look rather than imitating Fluent or Edge, and merges the tab strip
into the top of a frameless Windows window with flush `46x36` Minimize, Maximize/Restore
and Close caption buttons at the top-right corner while preserving Windows 11 rounded
corners, theme-coloured borders, Snap, Narrator, high contrast, reduced motion and display
scaling (checked at 100% and 150%). Every edge resizes a restored window: Windows keeps
its invisible resize border outside the left, right and bottom edges (the window
subclasses `WM_NCCALCSIZE` so only the caption is removed), and a 4px strip
(`#resize-top`) along the top of the chrome resizes the top edge and its corners.
Density is compact and desktop-first: 32px controls, 13px text, 4px spacing steps.

**Key Characteristics:**
- Graphite tonal layers and 1px hairlines; shadows only on things that float.
- One signal colour per theme, used for state, never for decoration.
- The address line is the single emphasised element; the origin is set heavier than the path.
- Segoe UI Variable throughout: Display cut for headings and the origin, Text cut for everything else.
- Plain-word state readouts over icons alone; every icon button has a name and a shortcut in its tooltip.
- Compact desktop density: 32px controls, 13px body, a 4px spacing scale.

## Colors

Cool graphite neutrals with one saturated signal per theme; the Light theme inverts to
cool paper and ink with a cobalt signal.

The browser ships five themes. **Dark** (the default) defines every token. **Slate**
and **Plum** retint only the five surfaces, the hairline, the field hairline and the
signal; **Black** retints the same surfaces and both hairlines but keeps Dark's amber
signal. All three inherit text, disabled and warning colours from Dark; **Light**
redefines the full set. Theme values live on `:root` and `body[data-theme=…]` in `src/ui/toolbar.html`, and their
names are read by the `ui::tests` contrast checks, so they must stay stable.

### Primary (the signal, one per theme)
- **Signal Amber** (Dark and Black): selected-tab top rule, focus rings, loading bar, saved-bookmark
  star, checkbox and progress accent, the private-window label, the
  permission-request border, and the Glow new-tab background tint.
- **Harbour Blue** (Slate): the same roles in the Slate theme.
- **Lilac** (Plum): the same roles in the Plum theme.
- **Cobalt** (Light): the same roles in the Light theme, with white text on it.
- **On Signal** (Dark/Black/Slate/Plum: graphite surface; Light: white): text set on a signal fill.

### Neutral (Dark)
- **Graphite Strip**: the tab strip and the vertical tab column; the darkest layer.
- **Graphite Surface**: the toolbar row and the selected tab (which joins it).
- **Graphite Panel**: dropdowns, the library column, Privacy & security, the new-tab page and its recent-page cards, an own-engine tab's stopped and refusal pages.
- **Graphite Card**: default button fill, the new-tab site tiles, the search pill's submit button and the recent card's site chip.
- **Graphite Field**: the address line and text inputs; slightly darker than the surface so the field reads as a recess.
- **Instrument White**: primary text.
- **Dial Grey**: secondary text, inactive tab titles, icons at rest, hover borders.
- **Hairline**: every 1px border and divider.
- **Field Hairline** (`--field-line`): the border of the address line and the new-tab search pill, and the dashed outline of the Add favorite tile, a step brighter than Hairline so the field's edge keeps 3:1 against the toolbar and the field (WCAG 1.4.11). Paper Field Hairline is its Light value; Slate and Plum retint it.
- **Disabled Grey**: disabled control text.
- **Warning Coral**: *Not encrypted* / failed connection, notices, settings errors.
- **Warning Coral** also marks destructive buttons; a notice in it is always a problem.
- Hover and pressed states are translucent washes of the text colour (7% and 14% on dark, 6% and 12% on light), not separate hues. The menu backdrop over a full panel is a 45% black scrim (28% ink on Light).

### Neutral (Black)
- **Black Surface** (`#000`): all five layers (strip, surface, panel, card and field), so an OLED screen lights only text, icons and edges. Edges carry the layering: the strip meets the toolbar, and dropdowns, tiles and cards stand out, by their hairlines alone.
- **Black Hairline** (`#333333`) and **Black Field Hairline** (`#6B6B6B`, 3.9:1 on black): neutral grey, since Dark's graphite tint shows on true black.
- The Dusk and Panels new-tab backgrounds blend two of these layers, so in Black they look like Plain; Glow and the wallpapers still show.

### Neutral (Slate and Plum)
- **Slate** and **Plum Strip / Surface / Panel / Card / Field**: Dark's five layers in the same order of lightness, tinted blue in Slate and violet in Plum.
- **Slate** and **Plum Hairline / Field Hairline**: the same two edge roles, tinted to match. Text, disabled and warning colours are Dark's.

### Neutral (Light)
- **Paper Strip / Paper Surface / Paper Panel / Paper Card / Paper Field**: the same five layers, from greyest to white.
- **Ink** and **Ink Secondary**: primary and secondary text.
- **Paper Hairline**, **Paper Disabled**, **Warning Crimson**: as their dark counterparts.

### Window controls
- **Caption Close** and **Caption Close Pressed**, with **On Caption Close** for the cross: Windows' own red on the window's Close button, on hover and press only, the same in every theme. It is a Windows convention, not a warning, and nothing else uses it. In high contrast it yields to Highlight.

### Named Rules
**The One Signal Rule.** Each theme has exactly one signal colour, and it only ever means *active, focused, in progress, private or waiting for your decision*. It never fills a large area at full strength: its biggest solid uses are the 2px loading bar, the selected tab's 2px top rule and the small private label. The one area use is the new-tab **Glow** background, which mixes 10% of the signal into the surface and only when the user chooses Glow.

**The Theme-Token Rule.** New surfaces use the theme variables (`--surface`, `--panel`, `--accent`, …), never literal colours, so all five themes and high contrast work without extra code. Website colours never enter the chrome; the new-tab backgrounds Plain, Dusk, Glow and Panels are mixed only from the current theme's own tokens.

**The Wallpaper Rule.** The one owner-approved exception ("Drawn + your own", 2026-11-26) to the Theme-Token Rule is the new-tab wallpapers, the only chrome surfaces that carry literal colours. The four drawn wallpapers (Aurora, Dunes, Horizon, Contours) are inline SVG data URLs, each with a dark rendition for Dark, Black, Slate and Plum and a light one for Light; **Your picture** is the user's own PNG, JPEG or WebP from the profile, set as a checked `data:` URL. Every wallpaper sits under washes of `--panel`: a linear wash from 12% at the top to 58% (40% to 72% on Your picture) and a radial hero wash behind the clock, search and caption (62%; 82% on Your picture). On Your picture the date, the clock's day period, the caption and the tile names switch from Dial Grey to the text colour. Together these keep secondary text at 4.5:1 or better (measured: Dark Aurora lowest at 4.55:1, Your picture on Light 7.7:1 and up). High contrast replaces every background with Canvas, and the signal colour never appears in a wallpaper.

## Typography

**Display Font:** Segoe UI Variable Display (with Segoe UI, sans-serif)
**Body Font:** Segoe UI Variable Text (with Segoe UI, sans-serif)

**Character:** Windows' own variable family, used in its two optical cuts: the Display
cut tightened slightly for headings and the address origin, the Text cut for every
control. It reads as part of the operating system without copying its controls, and
no web font is ever loaded (the toolbar's security policy forbids it).

### Hierarchy
- **Clock** (600, `clamp(64px, 9vw, 104px)`, 1, −0.04em, tabular figures, Display cut): the new-tab desk clock only, in the text colour. The day period (AM/PM, when the locale has one) follows at 0.24em in Dial Grey after a 0.2em gap, so the time stays the one focal reading.
- **Greeting** (600, 19px, 1.3, Display cut; the Title values): the line under the clock ("Good morning" and so on), in the text colour.
- **Date** (400, 13px; the Body values): the weekday and date under the greeting, in Dial Grey.
- **Headline** (600, 28px, 1.15, −0.01em): full-panel titles. **Headline column** (22px) replaces it in the library column and on a stopped or refusal page, whose sentence is 15px regular.
- **Title** (600, 19px, 1.3): section headings on full panels (Background tabs, Appearance, Extensions).
- **Subtitle** (600, 15px, 1.3): sub-sections (Recent pages, centred over its cards on the new-tab page).
- **Dropdown heading** (600, 14px, 1.3): the heading of a dropdown (site information, star, shield).
- **Search field** (400, 17px): the new-tab search pill only.
- **Address origin** (600, 15.5px, −0.005em, Display cut): the host in the address line; the rest of the URL follows at 15px in Dial Grey.
- **Body** (400, 13px, 1.4; 1.5 on full panels): every control, menu item and tab title. Library row titles step up to 14px/600.
- **Label** (400, 12px): secondary text, form labels, the connection word (600), the shield count (600), shortcut lists.

### Named Rules
**The Origin-First Rule.** The site's origin is always the largest emphasised text in the toolbar. Nothing else in the tab strip, navigation row or bookmarks bar may be set at 600 weight and 15px or larger. The selected tab's title keeps regular weight at 13px; selection is marked by colour, surface and the top signal rule, so it never competes with the origin. Headings on full panels such as the library and new tab are below the toolbar and exempt.

**The Plain Word Rule.** State is written as a word as well as shown by an icon or colour (*Not encrypted*, a blocked-request count, "Private"), so it survives high contrast, colour blindness and Narrator. The one exception is the normal case, an encrypted connection: it is a quiet lock with no word on screen (its button is still named "Encrypted" for Narrator), so the word appears only when the state is worth reading and a change of state is a change of shape.

## Layout

The chrome is a stack of rows across the top of the window: the **tab strip** (min 42px
restored with 6px top padding, 36px maximized, tabs bottom-aligned, a 1px hairline along
its bottom that the selected tab covers, then the scroll arrows when tabs overflow, New
tab (+) and the all-tabs list (a down chevron) right after the tabs, an open drag area,
and `46x36` Minimize, Maximize/Restore and Close caption buttons flush with the
top-right window edge), the
**navigation row** (4px top, 8px bottom padding; hosting the flush caption buttons at its
right end when vertical tabs are on) with back, forward, reload/stop and home on the left,
the address line filling the middle and the profile button (with more than one profile)
and Menu (⋮) at the right, an optional **bookmarks bar** (28px items with `16x16` site
icons, borderless `4px`-rounded letter monogram chips in Graphite Card at 600, or 16px
folder icons in the text colour; All bookmarks sits at the right end behind a hairline
with its own library glyph, because it opens the library column rather than a folder),
a notice row, and the 2px **loading bar** (a signal segment that slides across in 1.2s
while a page loads, a still full-width bar under reduced motion, and a 1px bottom hairline while
idle so the toolbar cleanly separates from full panels and light webpages). The page view
starts below `--chrome-height` (120px).

The same trusted document is also used for two side views, chosen by `data-role`: the
**vertical tab column** (one tab per row, 4px gaps, hairline on its right edge) and the
**library column** at the right of a live page or the new-tab page (260-640px wide,
hairline on its left edge, an 8px drag handle, and a fixed 36px top caption strip holding
the flush window controls whenever `New tab` sits beside it). Full panels (Settings, new tab) are padded
24px × 32px with content capped at 1040px (Settings: one centred 760px column) and explanatory prose capped at 68ch (`text-wrap: pretty`); panel headers and the Settings section bar stick to the top with an active-section signal underline so section navigation and Back to page (F7) stay reachable while scrolling. Settings sections are separated by 40px of space, not a rule (a rule doubled the section bar's hairline whenever a section was scrolled to); each explanation is one sentence, with any detail in a quiet disclosure. Its sections are Appearance, Profiles, Search, Background tabs, Privacy & security, Passwords, Import from another browser ("Import" in the section bar), Extensions, Clear browsing data and System (Default browser and Diagnostics); the new-tab body is a centred 820px column that starts `clamp(16px, 7vh, 88px)` below the toolbar (16px under 700px) and reads top to bottom as a desk clock, not a dashboard: the clock, greeting and date centred; 28px below them the search pill on a 640px measure with a one-line 12px caption beneath; 32px below that the site tiles in centred rows on a 528px measure (at most five 96px tiles per row with 12px gaps); then, 48px down, Recent pages as three cards on the same 640px measure (`auto-fill`, at least 190px each, 12px gaps), reaching the fold. At the foot sit two quiet toggles, Open bookmarks and Customize page; the add-favorite form (672px) and the Customize page tools (a 640px Graphite Panel box, 1px Hairline, 8px radius, holding Theme, Background, Choose picture… and Show recent pages) stay behind quiet disclosures.

Spacing follows a 4px scale (4, 8, 12, 16, 20, 24, 32, 56) with 2px reserved for the
tight gaps between tabs and toolbar buttons. Under 700px the navigation row wraps and
the address line takes its own full-width line, while the profile button and Menu stay
at the right edge; full panels drop to 16px padding.

## Elevation & Depth

Flat by default. Depth comes from tonal layering: the strip is the darkest layer, the
toolbar sits one step lighter, the selected tab takes the toolbar's colour so it reads
as joined to it, and fields sit a step darker as recesses. Edges are 1px hairlines.

### Shadow Vocabulary
- **Float** (`box-shadow: 0 6px 18px rgba(0,0,0,.35)`; Light: `rgba(27,36,48,.18)`): dropdowns, the address context menu and the confirmation dialog, the only floating surfaces.
- **Signal rule** (a 2px bar along the selected tab's top edge, inset 10px from each side so it never bends around the rounded corners): an inset rule, not an elevation. In the vertical column the selection is a short 3px rounded bar instead (see Tabs).
- **Focus ring** (`outline: 2px solid <signal>; outline-offset: 2px`): every focusable control. The address line instead shifts its border to the signal and adds a 1px signal ring. A tab instead rings its whole card inset 5px (`outline-offset: -5px`), so the ring stays 3px clear of the signal rule along the top and is never clipped by the strip.

### Named Rules
**The Float-Only Rule.** Only a surface that floats over the page gets a shadow. Cards, buttons, tabs and panels never do.

**The Live-Page Rule.** While a dropdown is open, the page behind it stays live and undimmed: video keeps playing and a press on the page closes the dropdown. Over a webpage the toolbar is clipped to the chrome and the dropdown's rounded shape, so the dropdown's own shadow is not drawn there; its Hairline border marks its edge. Over a full panel (the new-tab page, Settings) the panel is dimmed by the menu backdrop scrim, except under the address suggestions, which never dim anything.

## Shapes

Gently rounded, with the radius following function. Rectangular controls (buttons,
inputs, menu items) use 6px; dropdowns, recent-page cards and tab tops use 10px, the
address suggestions 12px and the address field's context menu 8px; the
56px new-tab site tile uses 14px and its hover area 12px; small badges use 4px. Things
the eye scans along (the address line, the security badge, the shield, the round
navigation buttons, the 52px new-tab search pill and its 40px submit button, and a
site tile's 22px remove button) are fully rounded at half their height (`pill-22` to
`pill-52`, `location`), which sets them apart from the boxy controls. A new pill uses half its own
height; add it to the scale rather than rounding to the nearest step. Tabs are cards rounded only at the top so they join the toolbar below.
Icons are drawn for this project on a 24px grid: 1.8px round-capped strokes, no fills
except the menu dots, the pin and a saved bookmark's star.

## Components

### Buttons
Calm and exact; they confirm a press with a 1px dip, nothing more.
- **Shape:** gently rounded (6px), 32px tall, 12px horizontal padding.
- **Default:** Graphite Card fill, Hairline border, Instrument White text.
- **Main:** Instrument White fill (the text colour) with a label in the surface colour; only for the first action of a page the browser shows in place of a tab's page, such as Try again on a stopped page or Open in system engine on a refusal page. Hover and press fill it with Dial Grey instead of the wash.
- **Quiet:** transparent with no border; used for toolbar, tab-strip, menu and list-row actions. Hover adds the text-colour wash.
- **Destructive:** the default button with Warning Coral (Warning Crimson on Light) text, and its border turns that colour on hover. Used for actions that delete or clear (Clear selected data…, Clear all history…, the confirmation's action). The label names the action.
- **Hover / Active / Focus:** hover brightens the border to Dial Grey; active applies the pressed wash and moves 1px down; focus shows the 2px signal ring. Transitions are 120ms ease and switch off under reduced motion.
- **Disabled:** no fill, no border, Disabled Grey text, including destructive (coral) buttons, so an unavailable Delete never looks armed.

### Navigation icon buttons
- Round (34px circle), transparent, an 18px stroke icon centred. Hover adds the wash. Reload swaps with Stop while loading. Every one has a label and its shortcut in the tooltip.

### Inputs / Fields
- **Style:** Graphite Field fill, Hairline border, 6px radius, 32px tall; placeholders use Dial Grey (`--secondary`, `opacity: 1`) so every theme meets 4.5:1 AA contrast; carets and text selection follow the theme signal (`caret-color: var(--accent)`, 28% signal mix). The new-tab search is a 52px pill (26px radius) with a Field Hairline border, 17px text and 22px left padding; its submit is a 40px round button (20px radius, Graphite Card, no border, an 18px drawn arrow) set 6px inside the field's right end and named "Search or go" (tooltip "Search or go (Enter)").
- **Focus:** 2px signal outline; the address line shows a signal border plus a 1px signal ring.
- **Checkboxes and progress:** native controls tinted with the signal via `accent-color`.

### The location line (signature component)
The one bold element on the panel. A 36px pill in Graphite Field with a Field Hairline
border containing, left to right: the **security badge** (on an encrypted page a 28px
round button holding only a Dial Grey lock, with the wash on hover; while a page loads
the same round button turns a quiet Dial Grey arc (still in reduced motion), named
"Connecting" for Narrator, so the origin beside it never moves; otherwise a 28px pill
with the text-colour wash, an icon and a 12px/600 word, coral on *Not encrypted* or
failure, Dial Grey and regular weight on browser pages), the **address** (an origin-emphasised view whose subdomains collapse
before the registrable domain tail on narrow bars, hiding on focus to show the editable
field), the **key button** (30px round, Dial Grey; shown only while a website is in view
and there is a login to save or something saved to fill), the **star** (30px round, Dial Grey at rest, filled in the theme signal when the
current page is bookmarked) and the **shield** (32px pill, shown while the built-in ad
blocker runs in the window, normal or private, or once an extension that can or may
block requests is added; Dial Grey at rest, the text colour while a blocker can
block, with its blocked-request count in Dial Grey 12px/600 tabular
figures: a tally, not a warning). The shield is always a plain outline with no check
mark, so it never reads as a verdict on the site next to the lock (GrayText in high
contrast while no extension can block). When that extension has its own toolbar panel,
a click opens it (the extension's page, drawn by the extension) right-aligned 4px under
the shield, clipped to an 8px radius and sized to its content; the shield then reads
as pressed. A right-click opens the shield's own details dropdown.

**Address suggestions.** As the user types, the field completes a site in place, with
the added part selected, and a list opens 4px under the location line at exactly its
width: Graphite Panel, 1px Hairline, 12px radius, 6px padding, the Float shadow. The
first row says what Enter does now (open that address, or "Search with" the chosen
engine; in an own-engine tab, "Not a web address" for words; text that looks like a
login stands alone, as Enter refuses it and never searches); up to six pages from history and bookmarks follow. A row is 36px tall with an
8px radius: a 16px Dial Grey icon for its kind (globe, magnifier, clock or star), the
title in the text colour, then a hyphen and the address in Dial Grey, which shortens long before
the title does. Matched words are set at 600, never coloured. Hover adds the wash; the
row picked with the arrow keys takes the pressed wash and a 3px signal bar along its
left edge (a Highlight outline in high contrast). The keyboard stays in the field, and
nothing behind the list is dimmed.

**Password panel.** The key button opens a 340px dropdown with the site in its heading.
When a sign-in can be saved it opens by itself with Save focused: "Save password for
example.com?", the username, one line on where passwords are kept, then Never for this
site, Not now and Save as equal default buttons. Otherwise it lists one full-width button per saved login, named
"Fill" and the username (on Linux also "Fill contact details"), then Import passwords….
A form is filled only by one of those Fill buttons.

**Fullscreen notice.** When a page enters fullscreen the chrome is hidden and, for 4
seconds, a single Graphite Panel bubble (1px Hairline, 8px radius, 44px tall, at most
440px wide and 16px from the top, centred) reads "**host** is now full screen" in
14px text-colour type with the host at 600, then "Press **Esc** to exit" in Dial
Grey. It has no motion and no close button; it simply goes away.

### Tabs
- **Width:** every tab is 240px until the strip is full; then all shrink together to 64px before the strip scrolls, so a title change never moves another tab. After a close with the close button, every tab keeps its width while the pointer stays in the strip, so the next close button slides under the pointer; widths are released when the pointer leaves or a tab opens.
- **Inactive:** transparent cards, 36px tall; title in Dial Grey, fading out over its last 20px when it is too long (no ellipsis); a 1px hairline separates neighbouring inactive tabs; the drawn close button sits at 55% opacity until hovered, and on a tab narrower than 96px it appears only on hover.
- **Active:** takes Graphite Surface to join the toolbar, the signal rule along its top edge and a regular-weight 13px title in Instrument White. It keeps at least 120px however full the strip is, so the selected tab always shows its title, and it is scrolled back into view when the scroll arrows appear.
- **Opening:** a new tab grows into place in 180ms (`cubic-bezier(.2,0,0,1)`), in width in the strip and in height in the column. Tabs restored at start appear at once, as every tab does under reduced motion.
- **States:** a tab with no site icon shows the drawn globe; pinned tabs in the strip are a 44px card holding only the site icon, with no close button (middle-click, the tab menu's Close tab or Ctrl+W close them; their name stays on the tab for Narrator); sleeping tabs set their title in italic, and below 96px they drop the moon so the italic carries the state alone; a drop target shows a 3px signal rule on the insertion side.
- **Bookmark menus:** right-click (or Shift+F10 and the Menu key) on a bookmarks-bar button or a row in a folder's dropdown opens the **bookmark menu**, the tab menu's 220px rows and hairlines opened at the pointer (from a folder's dropdown it replaces that dropdown). A bookmark gets Open in new tab, new window and new private window; Edit bookmark… and Delete bookmark; Copy link; Add bookmark… and Add folder…; Manage bookmarks. A folder gets Open all in tabs (with its count once read), Rename folder… and Delete folder…, the same Add rows and Manage bookmarks. The rows ending in an ellipsis open a 340px **bookmark editor** where the menu was, in the star's form style; Delete folder… is a confirmation in the same panel with Cancel focused and Delete folder in the error colour.
- **Gestures:** middle-click closes any tab. Right-click (or Shift+F10 and the Menu key on a focused tab) opens the **tab menu**, a 220px dropdown under the tab that acts on that tab, not the selected one: Duplicate, Open in own engine (a website, while the own engine is on) or Open in system engine (an own-engine tab, except for test pages, typed words and refusal pages that do not offer it), Pin tab or Unpin tab, Move left and Move right (disabled at the end of the tab's pinned or unpinned group), then Close tab and Close other tabs (which keeps pinned tabs), then Reopen closed tab, with hairlines between the groups. The tab column has middle-click but no tab menu.
- **Page menus of the own engine:** right-click on an own-engine page opens the **link menu** (Open link in new tab, Open link in system engine, then Copy link address), on marked text the **text menu** (Copy; on a marked link Copy comes first in the link menu) or, off both, the **page menu** (Back, Forward, Reload, then Select all and Find in page, then Open page in system engine): the tab menu's 220px rows and hairlines, its corner at the pointer, moved left and up where there is too little room. Shift+F10 and the Menu key open the page menu in the page's top-left corner. An item that cannot act now is disabled; the system engine's items are left out for test pages. Escape and a press on the page close it, and the keyboard returns to the page.
- **Vertical column:** full-width rows, 8px radius on all corners; the active tab is marked by a 3px signal bar with rounded ends, inset 9px from the row's top and bottom, so it never bends around the corners.

### Profile button and picker
- **Profile button:** a 32px round button left of the menu button holding a 24px avatar: the profile's initial in white, 600 weight, on the profile's colour. Shown only when there is more than one profile (Settings → Profiles adds one), and hidden in private windows.
- **Profile colours:** eight fixed swatches, each at least 4.5:1 under a white initial and kept clear of every theme's signal and error colours (at least 20° of hue or 0.3 of lightness apart, checked by `ui::tests`), so an avatar never reads as "active" or as a problem: Teal `#0E6F7C`, Green `#1F7A4D`, Purple `#6B3FA0`, Brown `#8A4B1F`, Magenta `#9C2C6E`, Olive `#5E6A1E`, Taupe `#6E5F52`, Slate `#56606C`. Lists saved with the first palette (which reused Light's cobalt and crimson) load with the nearest new colour. Swatches are 24px circles; the chosen one carries a 2px text-colour ring outside a 2px gap, and focus adds the signal outline beyond it, so both show at once. In high contrast, avatars and swatches keep their colour with a 1px ButtonText border.
- **Profile identity stays the avatar.** Nothing else in the chrome takes the profile's colour; the window title names the profile when there is more than one.
- **Profile dropdown:** a 300px dropdown with the current profile (40px avatar, name, "This window's profile") over a hairline, then the other profiles as quiet rows (avatar and name, 36px; 44px with a second Dial Grey line, "Open in another window", when that profile is already open, whose action switches to it rather than opening another window; Up and Down move between rows), then Manage profiles and Add profile. It opens with focus on its heading, so a stray Enter never opens another profile. Add profile always goes through the editor in Settings → Profiles (name and color first).
- **Settings → Profiles rows** say why a profile cannot be deleted ("This window", "The Default profile can't be deleted", "It is open in another window; close that window to delete it.") and disable Delete while that profile is open.
- **Who's browsing?:** a 640 × 460 window on Graphite Surface with a 26px/600 display heading and 124px tiles (Graphite Panel, Hairline border, 10px radius) holding a 56px avatar and the name; Add profile is the last tile with a dashed outline. The Default profile's theme applies.

### Dropdowns
- Graphite Panel, 1px Hairline, 10px radius, 8px padding (12px for the site, star and shield panels), the Float shadow. Only one is open at a time, over the live page.
- **Find bar of the own engine:** a 50px Graphite Panel with a dropdown's border and corners at the page's top right corner, under every dropdown: a field, the count in 12px secondary text ("3 of 12", "1,000+", "Searching…", "No matches", with "in the part shown" on a page of which part is missing), previous, next and close. It is no dropdown: a press on the page, scrolling and opening the Menu leave it open, and it hides and comes back with its tab. Opening it puts the keyboard in the field with its text selected; closing it gives the keyboard back to the page. On the page, matches are yellow (`#FFFF00`) and the current one orange (`#FF9632`) whatever the theme.
- **Focus on opening:** menus (⋮, bookmark folders) focus their first item; a form (the star) its first field; every other dropdown (site information, shield, profile) its heading, which shows the signal focus ring to keyboard users only. A pending permission prompt focuses **Don't allow**.
- **"Own engine" beside the lock:** an own-engine tab has a quiet 28px outlined pill (Field Hairline, no fill, 12px/600) right of the connection badge in the address line, on refusal and stopped pages too. It opens the site-information dropdown, as the badge does. There, below the usual connection words, a 13px/600 heading "Own engine (experimental)" and one muted paragraph say that the own engine draws the pages in this tab, that scripts are off and that it keeps no cookies; Open in system engine takes the place of the Privacy & security button, and is left out where nothing can be opened there (test pages, typed words, a bad certificate). The tab itself has no sign of its engine.
- **A page covered by a full panel is not described.** While Settings or another full panel covers the page, the badge reads "Browser page", the address line shows the panel's name ("Settings"), and the star and shield are disabled. Settings carries no per-site readout; that lives in the site-information dropdown.
- **Settings → Passwords rows** show the site (without `https://`), the username in Dial Grey, then Show and Delete; a shown password stands under the username in the text colour, in Consolas (Liberation Mono on Linux) so `l`, `1` and `I` differ. It is the one text in the chrome not set in the interface face.
- **Menu (⋮):** labelled groups (New: New tab, New window, New private window and Reopen closed window, plus New own engine tab in normal windows of development builds once Settings > System > Own engine (experimental) is on; This page; This tab: Pin, Keep awake and Reopen closed tab, with moving tabs in the tab menu; Library; then Settings, Profiles… and Extensions…, which open Settings at those sections so the hidden profile button and shield can be found, and Keyboard shortcuts; then Exit on its own below a hairline), each with a 12px Dial Grey label and a hairline above it. Items are quiet full-width 32px buttons with the label at the left and the shortcut at the right in 12px Dial Grey. Zoom is one row: a label, then − / the current percentage / +. Keep tab awake and Exit show their state in that place instead of a shortcut (Exit: "Tabs return", "Tabs not kept" or, in a private window, "Nothing kept").
- **Permission request:** takes over the site-information dropdown as a modal (`role="dialog"`, `aria-modal="true"`, containing `Tab` / `Shift+Tab` inside the prompt) when a website asks, hiding the static connection details until answered so a misclick never dismisses the request. `#site-panel` itself takes a single 2px signal border (10px radius, 12px padding); a 14px/600 heading in plain words ("meet.example.com wants to use your camera"), the full origin, a Remember checkbox, a calm timeout notice that counts down only in the final 10 seconds, then Don't allow and Allow as two equal default buttons (Allow stays disabled during the initial 500ms double-click guard). Neither is styled as the primary action, so the design never nudges toward granting.

### Cards / Containers
- **Site tile (new-tab page):** a 96px column whose whole face is one quiet button (12px radius, the hover wash, 8px gap): a 56px tile on Graphite Card with a 1px Hairline and 14px radius, holding the saved site icon (a checked PNG data URL, drawn at 28px) or the name's first letter at 600 22px in the Display cut, over the name in 12px text-colour type with an ellipsis. Favorites come first, each with a 22px round remove button (Graphite Panel, a 12px drawn `×` in Dial Grey that turns the error colour on hover) at its top-right that appears on hover or focus (always shown in high contrast) and is named "Remove favorite <title>"; then the sites visited most, never in a private window, for ten tiles in all. The last tile is **Add favorite**: the same tile with a dashed Field Hairline outline, no fill and a Dial Grey plus, which opens the add form; it hides at twelve favorites. With no tiles, one muted centred line says how tiles appear. No shadow.
- **Recent card (new-tab page):** one button per page, Graphite Panel, 1px Hairline, 10px radius, 14px padding, at least 116px tall, no shadow; a 20px site chip (6px radius, Graphite Card, the host's first letter at 600 11px) and the host in 12px Dial Grey, the page title at 600 clamped to two lines, then the visit time ("Today, 9:41", "Yesterday, …" or the date) in 12px Dial Grey tabular figures at the bottom. Three cards, the latest three different addresses; hidden in private windows and when Show recent pages is off.
- **Library rows:** a hairline beneath each and a wash on hover. The whole title (14px/600, preceded by the bookmark's `16x16` site icon or letter monogram chip in Bookmarks, with a 12px Dial Grey time or folder and address beneath) is one quiet button that opens the entry; New tab, Edit and Remove follow as quiet Dial Grey buttons on the same line. History is grouped under `h2.day` 13px/600 Dial Grey day headings (Today, Yesterday, then the date).
- **Info rows** (downloads, extensions, remembered permissions): 12px × 8px padding, the same title and second line, actions at the right.

### Confirmation dialog
The browser's own modal `<dialog>` for anything destructive, never the system confirm box. Graphite Panel, 1px Hairline, 10px radius, 20px padding, the Float shadow, over a scrim; at most 440px wide. A 15px/600 question as the heading, one sentence on what happens, a list of what will be removed when there is a choice, a muted line on what is kept, then Cancel (focused) and a destructive button that names the action ("Clear data", "Revoke and close tabs"). Escape cancels. It closes, as a cancel, if its panel changes.

### Notices & Inline Validation
The line under the toolbar, the Settings status, and inline form validation lines (`.form-status`). Information (a completed action, progress) is set in the text colour with an info icon; a problem in the error colour with a warning icon, so the kind never depends on colour. Inline form validation keeps user input intact and marks the offending field with `aria-invalid="true"`. Anything not marked as information is a problem. 12px on an 18px line, up to two lines with the full text in the tooltip, and a drawn 28px dismiss button. An own-engine page of which something is missing has a notice of its own, as information, because the page itself shows (approved with the opening prototype, #189): it shows while its tab is selected and the window has nothing else to say, and goes when the page does or when it is dismissed. At the end of the row, before Dismiss, stands one button with the way on, Try again or Open in system engine (`#notice-way`, 26px high like Diagnostics). A page that wants to forward the person has a notice in the same place, before those about something missing, with the button Go to; dismissed, it makes room for the next. Ctrl+P in an own-engine tab uses the same row: "Printing is not available in the own engine yet.", as information, with Open in system engine beside it for a website. In the last 14 days in which a public build opens websites, own-engine tabs showing one say so in the same way; dismissed once, it stays away until the browser starts again.

### Own-engine hang prompt
When an own-engine tab's page process has not answered for 5 seconds, the page area keeps its last picture (none if it stopped answering while its tab was hidden), mixed halfway towards the theme's `--surface` colour, and the toolbar opens a 380px dropdown (role `alertdialog`) under the site indicator, like the permission prompt: "This page isn't responding" as its 14px heading, "Wait for it, or close the page. Reload starts it again." muted below, then Open in system engine (websites only; the tab stays, and is asked about again), Close page and Wait at the right, with Wait focused. Closing it any other way waits. It closes by itself when the page answers again.

### Own-engine page area
The page's picture is drawn at its own size from the top-left corner, never stretched. While the area is larger than the picture (a resize whose new picture has not arrived), the page's own background colour fills the rest, white before the first picture. A tab shown again has to be drawn again: after a tab switch the tab before stays in front until the picture is there, at most 500 ms; with no page in front before (a panel, the new-tab page or the tab before it closing), the background colour shows until then. Within a tab the page before and its title stay until the next page's first picture, without dimming or any other sign but the loading one, while the address field already shows the new address. It shows no focus ring when it takes the keyboard, as a website's view does not. A page that is higher or wider than the area gets a scrollbar at the right or bottom, 15px wide at every zoom, which takes its room from the page: a `#F0F0F0` track, a square-cornered `#808080` thumb with a fifth of the width free on each side and at least twice as long as the bar is wide, `#606060` while it is dragged, no arrow buttons, the corner in the track colour. The bars look the same in every theme and on every page, and are gone when nothing scrolls.

### Own-engine stopped page
What an own-engine tab shows when its page stopped (development builds, Windows): a page of the browser's own in the toolbar page, where the new-tab page is, on the panel colour with the tab strip and address line as they were and the library beside it if open. One left-aligned column 48px from the left edge (32px under 700px), at most 568px wide, starting `clamp(24px, 12vh, 120px)` down: "This test page stopped" in 22px semibold, the cause sentence in 15px 12px below it, then the address and "Try again starts it in a new page process." in 12px Dial Grey, 8px apart, and 20px below them the Try again button. Try again is the page's main button: filled with the text colour, its label in the surface colour, Dial Grey fill on hover. The keyboard goes to the heading when the page appears, so Narrator starts there, unless it is in the library, the tab column, a dropdown or an address being typed; Tab reaches the button; F7 goes to the button (to the heading of a page without one). It offers no "Open in system engine", because no other engine can open a test page; for a website the title is "This page stopped" and that button follows Try again. Nothing on it comes from the page.

### Own-engine refusal page
What an own-engine tab shows for an address it does not open, or for typed words: the stopped page's layout, colours, main button and keyboard rules, with its own words. For a website, "The own engine does not open websites yet", one sentence, the address, "Nothing was sent to this site." and Open in system engine; for words, "That is not a web address", one sentence, the words and Search in system engine. The button of these two opens a new tab. Three more are for when builds open websites (only in tests so far), each with one sentence, the address, "This time nothing was sent to this site." and Open in system engine: "This version is too old to open websites", "The own engine does not open websites on this Windows" and "The clock of this PC is wrong", which has Try again as its main button. Every other reason why a website does not open has its title, one or two sentences and, where it helps, a hint, all listed with their buttons in `Refusal::page` (`src/own_place.rs`; most only in tests so far, because no build opens websites). The first button is the main one: Try again where another try may help, Open in system engine where it cannot; a bad certificate offers only Try again, and an address too long for any engine offers nothing. Where the site forwarded to the refused address, "It forwarded to" and that address follow the first address in the same style. Both are cut after four lines, so that the buttons stay in view. The address field of an own-engine tab says "Enter address" while empty, and is empty on the Start page. A new refusal takes the keyboard to its heading, also when it replaces another one.

### Windows high contrast
Under `forced-colors`, every colour yields to system colours: icons stroke in ButtonText, focus becomes a 3px Highlight outline, and the active tab gains a Highlight outline and an underlined title so selection never depends on colour.

## Do's and Don'ts

### Do:
- **Do** use the theme variables for every colour so Dark, Black, Slate, Plum, Light and high contrast all work, and keep their names stable for the contrast tests (the new-tab wallpapers are the one exception; see the Wallpaper Rule).
- **Do** keep the signal colour for state: selected, focused, loading, private, a saved bookmark, a pending permission decision.
- **Do** ask before anything destructive in the browser's confirmation dialog, with Cancel focused and a button that names the action.
- **Do** keep permission choices equal in weight, and let only Allow grant: closing or waiting answers Don't allow.
- **Do** give every icon-only control an accessible name and put its keyboard shortcut in the tooltip.
- **Do** write state in plain words next to its icon or colour (*Not encrypted*, *Private*, a count).
- **Do** keep controls 32px tall (34px round navigation buttons, 36px location line) and spacing on the 4px scale.
- **Do** draw new icons on the 24px grid with 1.8px round-capped strokes.
- **Do** provide a reduced-motion fallback and a forced-colours fallback for every new state cue.

### Don't:
- **Don't** add a second accent colour or use the signal for decoration, solid large fills or illustration (the Glow background's 10% tint is the only area use).
- **Don't** put shadows on cards, buttons, tabs or panels; only floating dropdowns, menus and the confirmation dialog get the Float shadow.
- **Don't** use the Close button's red anywhere else, or the error colour for anything that is not a problem or a destructive action.
- **Don't** load fonts, images or anything else from a website or a CDN into the chrome; icons are inline SVG and favicons arrive as checked data URLs.
- **Don't** dim, freeze or replace the page behind a dropdown; it stays live (see the Live-Page Rule).
- **Don't** imitate Fluent or Edge controls outright, and don't break Windows behaviour (window dragging, caption buttons, Snap, Narrator, scaling) for the sake of the look.
- **Don't** set anything else in the toolbar larger than the address origin, or at 600 weight and 15px or more.
