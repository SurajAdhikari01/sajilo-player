# Accessibility Statement

## Commitment

Sajilo aims to be usable by everyone, including people who rely on keyboards, subtitles, high-contrast visuals, or assistive technologies. We treat accessibility bugs as real bugs and welcome feedback to improve the experience.

## Current Support

- **Keyboard navigation:** Core actions, playback controls, tab switching (`⌘1–5` / shortcuts), Settings (`⌘,`), and a keyboard shortcuts overlay are available directly from the keyboard.
- **Subtitles:** Configurable subtitle tracks, preferred language ordering, bundled subtitle ranking, and custom styling via `mpv`.
- **Scaling & typography:** High-DPI rendering on macOS, Windows, and Linux.
- **Audio:** Loudness normalization and audio track selection via the player menu.

## Supported Environments

- **macOS:** Apple silicon (macOS 13+)
- **Windows:** Windows 10 / 11 (x64)
- **Linux:** x64 with `libmpv`

## Known Limitations

- Sajilo is built with [egui](https://github.com/emilk/egui), which has limited screen-reader (VoiceOver / Narrator / Orca) integration compared to native OS toolkits.
- Some custom-drawn player controls and poster grids do not yet expose complete semantic labels or focus rings to assistive technologies.
- Release builds are not yet fully audited against WCAG 2.2 AA or platform accessibility checklists.

## Reporting Accessibility Barriers

If you encounter a barrier while using Sajilo, please open a GitHub issue with the title prefix `[Accessibility]` and include:

- Your operating system and version
- The assistive technology you use (if any), such as a screen reader, magnifier, or keyboard-only setup
- The screen or action where the barrier occurs
- What you expected to happen and what happened instead

We will review reports and prioritize improvements that have the highest impact.
