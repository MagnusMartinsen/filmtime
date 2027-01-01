# Verification

Use `npm ci` in this directory to install the pinned Playwright dependency, then
run tests in mcr.microsoft.com/playwright:v1.66.1-noble with static/ mounted
read-only at /app-static and this directory mounted at /work/tests. Mount the
node_modules directory at /work/node_modules. Tests use synthetic data only.

- ui.cjs: filters, watched state, film/series and mobile/desktop in Chromium/WebKit.
- regressions.cjs: numeric titles, translated search, session cleanup, poster and close styles.
- translations.cjs: Swedish/English catalogue parity, placeholders and source references (run with Node).
- languages.cjs: account language switching, movie/TV, guides, popup, admin, errors,
  AI language payload and blocked local storage in Chromium/WebKit.
- performance.cjs: authenticated production/staging benchmark, three fresh-browser
  runs each at desktop LAN and simulated mobile (80ms, 1.5MB/s download). Mount
  authorized session files read-only at /sessions; BENCH_URL selects the host.
  The script never prints credentials or sends AI/Watchlist mutations.

Rust tests execute in the Docker build. Physical iPhone installation, VoiceOver,
Apple TV handoff and real-provider relevance still require device/provider checks;
WebKit results alone do not claim those are verified.

- installation-smoke.py: fresh volume, legacy import, restart, masked integration responses, revision conflicts, offline recovery and live-restore refusal. Only synthetic data.
- setup.cjs: English/Swedish setup, owned-server choice and film/TV library selection in Chromium/WebKit. Plex OAuth itself is mocked.
- integrations.cjs: admin categories, masked keys, test versus save, revision conflicts and unsaved form navigation in Chromium/WebKit.

Discovery / preferences (0.14):

- `node personal-ranking.cjs`: explicit taste, discovery variety, persistent rotation,
  expired snoozes and strict hidden/watched exclusions, for movie and TV lists.
- `discovery.cjs`: lazy search payload, actor and bilingual plot search, three
  feedback choices/reset, narrow-screen action gaps, equal color columns, both
  Hermes selectors, and session cleanup in Chromium/WebKit.
- Rust tests cover a metadata guide with AI unavailable AND its semaphore occupied;
  account-scoped preference patches; Hermes model listing/generation against a
  local protocol fixture; and soft romantic tone versus explicit genre constraints.
- `python3 relevance-eval.py --output ../reports/<name>.json`: **real API calls**
  to the currently configured primary provider, using a local authorized admin
  session. 60 curated Swedish/English plot/theme questions over films and series.
  Cloud API charges may apply. Does not change providers or user preferences.
  Use `--case-id movie-10-en --case-id movie-10-sv` for targeted regressions.
  Records known-anchor recall, valid result IDs/kind and latency. Unjudged titles
  are not false positives; this is not exhaustive precision or human satisfaction.
- `python3 relevance-index-baseline.py`: compares the same anchors against raw
  lexical/vector/fused rankings at 6, 24 and 100. Read-only calls to the local index.
  No recommendation provider is invoked.

Ordinary browsing requests `/api/catalog?cards=1`. Full search metadata and both
cached plot languages are requested only after text input, once per catalog
version. Full server metadata and detail endpoints remain available.

Follow-up fixes in 0.14.1: cached Radarr/Sonarr genre union keyed by exact IMDb ID,
with bounded public-field-only lookup and file-change invalidation. Tests also
cover sci-fi/fantasy guide keywords, incomplete Plex tags, Swedish/English strict
category requests and ordinary descriptive wishes. No index rebuild is needed
for these lightweight category lookups.

The full 60-case evaluation was run during implementation; successful baseline
cases retain their `testedBuild`. Failed cases and affected nearby intents are
rerun against the deployed release. `--resume-from` preserves successful cases
and resumes incomplete/failed cases; it does not pretend all retained cases ran
on the new build. Separate targeted reports retain every prior result for review.
