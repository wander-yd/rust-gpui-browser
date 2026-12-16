# Decisions

Newest last. One line each: date, decision, why, who decided.

- 2026-12-16 Embed CEF as a windowed child window below the GPUI toolbar, not off-screen rendering into a GPUI texture. Cost accepted: GPUI cannot draw over the page, so suggestions and menus need separate popup windows. (Andrew)
- 2026-12-16 Hybrid build: write, compile and measure in cloud Linux; one Windows verification on the owner's laptop at the end. (Andrew)
- 2026-12-16 Prototype code goes in via PR, never straight to `main`. (Andrew)
- 2026-12-16 Adopted the portable-ai-brain v1.1.0 maintenance rules via `AGENTS.md` and the PR template. (Andrew)
