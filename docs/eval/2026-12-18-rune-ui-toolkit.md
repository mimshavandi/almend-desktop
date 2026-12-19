# Evaluation: Rune (Rust UI toolkit), 2026-12-18

**Verdict:** don't adopt now. Revisit for the phone app once Rune is released and runs on iOS and Android.

## What it is
Rune ([github.com/anomalyco/rune](https://github.com/anomalyco/rune)) is a native, GPU-drawn UI toolkit for Rust from Anomaly, the team behind opencode. The repository, as read on 2026-12-18, says it is MIT-licensed and was created in October 2026. It is pre-release: it's used as a git dependency, it has no tagged releases, and it doesn't take outside pull requests. It has an accessibility bridge and IME (input method) support.

## Why not for the desktop app now
- **Artifacts need a web view.** Artifacts are HTML, React, SVG and Mermaid pages run in a sandboxed web view (ADR-0024). A native toolkit can't draw them, so we would still need a web view beside it.
- **It would mean rewriting the whole UI.** The desktop UI is TypeScript on Tauri. Moving to Rune means rewriting every screen and the design system.
- **It's immature.** A pre-release toolkit with no releases and no outside contributions is a risk for a product's main interface.

## Where it could fit later
- **Phone app.** The direction is one codebase for all platforms where possible. Today ADR-0019 builds the iPhone app in SwiftUI over the Rust engine (UniFFI), with Kotlin bindings for a later Android app. That means a separate UI per platform. A Rust toolkit that runs on desktop, iOS and Android could replace those native UIs with one, if it reaches that point. Tauri 2 mobile (option C in ADR-0019) is the other one-codebase path. ADR-0019 rated it heavier, and it needs native plugins for Secure Enclave signing and push.
- **Inline blocks.** Rune could draw the inline blocks (ADR-0034) natively, because they are data, not web pages.

## What to check before revisiting
- tagged releases and an outside-contribution policy;
- iOS and Android support, including the Secure Enclave and push integration ADR-0019 needs;
- accessibility on each platform (VoiceOver, TalkBack, screen readers on desktop);
- licences of its dependencies.
