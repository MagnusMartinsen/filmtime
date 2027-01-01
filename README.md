<p align="center"><img src="static/app-icon.png" width="112" alt="Filmtime popcorn mascot"></p>

# Filmtime

### Less scrolling. More watching.

A self-hosted discovery companion for your Plex movies and TV shows.
Find something worth watching with fast library search, a metadata-powered guide,
personal recommendations and optional AI — in English or Swedish.

**Private preview · MIT · Docker · AMD64 + ARM64**

> Version **0.15.0** is available as a private GHCR image for AMD64 and ARM64.
> Both native builds and installation tests passed, along with backend and browser
> verification. [View the verified build](https://github.com/MagnusMartinsen/filmtime/actions/runs/53178356068).
> Repository and image access require authorization during the private preview.

![Filmtime movie discovery on desktop](docs/screenshots/movies-desktop.png)

*Actual Filmtime interface with fictional demonstration titles and placeholder
artwork. No private library or account data is shown.*

## Your library, easier to explore

- **Movies and TV shows.** One consistent interface for both libraries.
- **Search your way.** Search titles, actors, genres and cached descriptions in
  English or Swedish. Filter by year, IMDb rating and watched status.
- **A guide without AI.** Choose genres, mood, years and the number of suggestions.
  The guide works from metadata without calling a language model.
- **Optional AI discovery.** Describe what you want to watch. Configure primary
  and secondary providers, including Claude, OpenAI, Ollama or a local
  OpenAI-compatible Hermes endpoint. Models and API accounts are supplied separately.
- **Personal suggestions.** History, preferences and hidden titles stay scoped
  to each account. Refresh suggestions when you want something different.
- **Watchlist and details.** Explore descriptions, ratings, collections and trailers;
  manage your Plex Watchlist and open titles in Plex.
- **Fast shared caches.** Reuse posters and metadata across accounts while keeping
  personal history and preferences separate.
- **An admin area that helps.** Configure integrations, account access, AI and theme
  colors; inspect missing metadata and refresh descriptions and posters by title.

| A focused guide | Designed for smaller screens |
|---|---|
| ![Movie guide](docs/screenshots/guide-desktop.png) | <img src="docs/screenshots/series-mobile.png" width="280" alt="TV discovery on mobile"> |

## Start with Plex. Add more when you need it.

| Connection | Purpose |
|---|---|
| Plex — required | Library, sign-in, playback links and Watchlist |
| Tautulli — optional | Additional viewing-history integration |
| Radarr / Sonarr — optional | Movie/series metadata integration |
| Seerr — optional | Discovery and additional metadata, including translated descriptions |
| Claude / OpenAI / local endpoints — optional | Natural-language recommendations |

The initial setup supports one Plex server. Optional integrations have separate
settings; the basic Compose installation does not deploy Plex, AI models or the
indexer. Filmtime is a discovery companion, not a media player or media provider.

## Docker quick start

Download `compose.registry.yaml`
and `.env.example` from this repository. Private-preview images require access
and a Docker login to GHCR; see [installation](INSTALL.md).

```sh
cp .env.example .env
# Edit BIND_ADDRESS and ALLOWED_HOSTS for your environment.
docker compose -f compose.registry.yaml up -d
docker compose -f compose.registry.yaml exec filmtime filmkvall setup-code
```

Open **http://localhost:8110/setup**, enter the local setup code, sign in with
Plex and select your server and libraries. For remote access, configure your
hostname and an HTTPS reverse proxy. The default binds to localhost.

Prefer building now? Clone or extract the source and run:

```sh
docker compose -f compose.example.yaml up -d --build
docker compose -f compose.example.yaml exec filmtime filmkvall setup-code
```

See [INSTALL.md](INSTALL.md) for network access, upgrades, recovery and current
limitations. Keep the `/data` volume across upgrades and back it up privately.
Never commit configuration, tokens, sessions or library caches.

## Mobile-friendly

Use Filmtime in a browser or add it to your iPhone Home Screen. Movie and TV
views share the same controls, language settings and compact layouts. Physical
device behavior can differ from automated WebKit tests.

## Development and releases

Rust backend, embedded HTML/CSS/JavaScript frontend, Docker packaging and automated
Rust/browser/installation tests. See [test instructions](tests/README.md),
[contributing](CONTRIBUTING.md) and [security](SECURITY.md).

The container workflow builds and installation-tests AMD64 and ARM64 separately
before combining them into `ghcr.io/magnusmartinsen/filmtime:0.15.0` and `:latest`.
Future releases are started manually after private review. See [release checklist](docs/RELEASING.md).

Create a source archive with a verified SHA-256 manifest:

```sh
python3 scripts/release-files.py --public --package dist/filmtime-source.tar
```

## License and credits

Created by **MagnusMartinsen**. Code is available under the [MIT license](LICENSE).
The popcorn mascot was generated with OpenAI; see [asset provenance](ASSET-RIGHTS.md)
and [third-party notices](THIRD_PARTY.md). Filmtime is not affiliated with Plex
or the other services it connects to.
