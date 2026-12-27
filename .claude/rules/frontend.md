---
paths:
  - "frontend/**"
---

# Frontend rules

- `src/app/` has the routes and the frame of the site, `src/features/<feature>/` everything of one
  feature, and `src/shared/` what several features use. Features import from `shared`, never the
  other way.
- Call the API only through `request` in `src/shared/api.ts`, with one `api.ts` per feature for its
  endpoints and types. The contract of the auth endpoints is `docs/back/auth/api.md`.
- A 401 from any call makes the user a guest (`AuthProvider`). Do not handle it in a page.
- Submit through `useSubmit`: it allows one request at a time, keeps the error for the page, and
  counts down `Retry-After`.
- Styles go in CSS files. The pages' `Content-Security-Policy` blocks inline scripts and `<style>`,
  and anything from another origin.
- The server validates. A form only helps, with `required`, types and hints; do not copy the rules.
- Tests render the whole site against a fake API (`src/test/app.tsx`), in `StrictMode` as in
  `main.tsx`, and find things the way a user does: by label, role and text.
- `npm test`, `npm run build` and `npm audit` must pass. Commit `package-lock.json`; CI and Docker
  install with `npm ci`.
