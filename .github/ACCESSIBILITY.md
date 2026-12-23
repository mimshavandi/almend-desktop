# Accessibility

We want Almend Desktop to be usable by everyone, including people who use a keyboard only, screen readers, magnification or high-contrast settings. This page says what we aim for, how to tell us about a barrier, and what happens next. The full statement is [docs/legal/accessibility.md](../docs/legal/accessibility.md), published at [almend.ai/accessibility](https://almend.ai/accessibility).

## Our priorities

Our **target** is [WCAG 2.2](https://www.w3.org/TR/WCAG22/) level AA, applied to a desktop app (see EN 301 549, chapter 11). It is a target, not a claim: **Almend Desktop does not claim full conformance yet.**

What we check today:

- every control has an accessible name, role and state, and focus moves on purpose;
- an end-to-end test runs the real app on Linux and Windows in CI and fails on any serious or critical axe-core finding;
- before each release, we walk through the main flow using only the keyboard.

The design rules are in [docs/design/design-system.md](../docs/design/design-system.md), section 7.

## Report a barrier

If something is hard or impossible to use, tell us in whichever way suits you:

- **Email:** hello@almend.ai.
- **A GitHub issue:** [open an accessibility issue](https://github.com/mimshavandi/almend-desktop/issues/new?template=accessibility.yml). It gets the `accessibility` label.
- **In the app:** **Settings → General → Help and legal → Report a problem.**

It helps if you tell us what you were trying to do, your operating system and any assistive technology you use, but **you don't have to**. We never ask you to say whether you have a disability, and we don't need screenshots or recordings. A plain description is enough.

## What happens next

We read every report, acknowledge it and decide how to deal with it. We aim to reply within 72 hours. What we already know is missing is listed under [Known limitations](#known-limitations).

## Supported environments

Almend Desktop runs on macOS, Windows and Linux.

- **Linux and Windows:** automated accessibility checks run in CI.
- **macOS:** checks are manual, from a release checklist, because WKWebView has no WebDriver.
- **Screen readers:** we have not yet formally tested with VoiceOver (macOS), NVDA or Narrator (Windows), or Orca (Linux). We won't claim the app is accessible to them until a full pass is done.

## Known limitations

The list is kept in one place, [Known gaps](../docs/legal/accessibility.md#known-gaps). It covers screen readers, content that AI models generate (answers and artifacts), artifacts on Windows, and the modes we haven't checked yet (high contrast and forced colours, zoom to 200%, reduced motion).

## Who maintains this

The project's owner maintains this page and the accessibility statement. To give feedback on either, write to hello@almend.ai or open an accessibility issue.
