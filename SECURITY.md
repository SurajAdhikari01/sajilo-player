# Security Policy

## Supported Versions

Security fixes are applied to the latest release series only:

| Version | Supported |
|---|---|
| 0.5.x | Yes |
| < 0.5.0 | No |

## Reporting a Vulnerability

If you discover a security vulnerability in Sajilo, **please do not open a public issue**.

Instead, report it privately via [GitHub Private Vulnerability Reporting](https://github.com/SurajAdhikari01/sajilo-player/security/advisories/new).

Please include:

- A clear description of the issue and its potential impact
- Steps to reproduce or a minimal proof of concept
- The Sajilo version and operating system (macOS / Windows / Linux)
- Any relevant logs (with tokens, cookies, API keys, and debrid credentials redacted)

## What to Expect

- We aim to acknowledge reports within **7 days**.
- Confirmed issues will be fixed in a patch release and credited to the reporter (unless you prefer to stay anonymous).
- Note that Sajilo stores third-party credentials (such as TMDB, Trakt, Simkl, or debrid keys) locally and communicates with user-configured add-ons and servers. Please verify whether an issue originates in Sajilo itself or in an upstream dependency (`mpv`, `ffmpeg`, `librqbit`, etc.).
