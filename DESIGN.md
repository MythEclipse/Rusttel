# Rusttel design notes

## Six decisions

- **Product and first action.** A self-hosted observability console for metrics, logs, traces,
  alerts and dashboards. The first action is reading the current state of the tenant, then
  jumping into a query or the auto-generated all-stats dashboard.
- **Type by role.** Instrument Serif for page titles, big numbers and wordmark; Instrument Sans
  for UI and body; the system monospace stack for queries, labels, timestamps and data tables.
- **Colour with jobs.** Dark pine-black ground `#070b09`, panel `#0c120f`, hairline `#1d2a22`,
  ink `#eef3e7`, muted `#9ba99d`, phosphor-lime accent `#d6f36b` for primary action/active
  state/focus, plus semantic ok/warn/danger/info and six chart tokens. A light paper theme
  overrides the same semantic tokens.
- **One motion idea.** A single signal rule draws under each page title on arrival; panels
  rise 6px with a short stagger. Everything is optional under `prefers-reduced-motion`.
- **Layout and shape.** Masthead + numbered horizontal index nav; no sidebar rail and no
  floating cards. Hairline panels, square 2px corners, underline form fields, ruled tables,
  editorial type scale and a faint fixed grid ground.
- **Facts to keep true.** Rusttel's real endpoints (`/v1/metrics`, `/v1/logs`, `/v1/traces`,
  `/api/v1/query`, `/loki/api/v1/push`, `/metrics`), real version from shared props, real
  storage mode and tenant names from the API; no invented product claims.

## Tokens

All tokens live in `resources/css/app.css` under `@theme`; `html.light` overrides the same
names for runtime theming without `@theme inline`. Shared primitives live in
`resources/js/components/ui.tsx`.

## Brand assets

Pixel-crisp emblem, console illustration, and social assets live in `public/` (`logo.png`,
`favicon.svg`, `favicon.ico`, `favicon-16x16.png`, `favicon-32x32.png`, `apple-touch-icon.png`,
`icon-192.png`, `icon-512.png`, `og-image.png`, `hero-console.webp`, `site.webmanifest`) and are
rendered through `resources/js/components/BrandMark.tsx` with the `.pixelated` utility.
