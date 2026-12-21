Nathan's Movie DB
=================

A watchlist for movies and TV shows, with one manually ordered list per content
rating. Search TMDb or OMDb by title and click a match to add it. The search result
shows which list it belongs to and offers links to view that list or remove the
title. Within a list, use **Up** and **Down** to set the viewing order. Each
title shows a poster when available and links to IMDb when it has an IMDb ID.
TMDb titles without an IMDb ID link to TMDb instead.

Lists are created on the first add and disappear when their last title is
removed. Movie and TV ratings are separate (for example, `PG` and `TV-PG`), and
titles without a content rating go in **Unrated**.

Use **Link** next to a movie to search saved series by name or create a new
series. With TMDb, the link page suggests a name when the movie belongs to
a TMDb collection. A series appears only in the rating list of its most mature
movie. If that movie is removed, the group moves to the highest remaining rating.
Unrated and unrecognized ratings sort above known ratings. Click the series row, which
uses the first movie's poster, to expand its movies and see their individual
ratings. Use the group's **Up** and **Down** buttons without expanding it, or
the movie's own buttons to set its position within the group. **Re-link** moves
a movie to another series; **Unlink** returns it to its original rating list as
a standalone title. A series with one remaining movie stays intact. IMDb links
open in a new tab.

In `lists.json`, a standalone movie is a flat `{"type":"Item", ...}` object.
A group is `{"type":"Series", "title":"Star Wars", "entries":[...]}`, with
flat movie objects inside `entries`. Existing untagged movies still load.

## Local use

Install [rustup](https://rustup.rs/) to use the Rust version pinned in
`rust-toolchain.toml`. TMDb is the default catalog. If your TMDb API key or
read access token is in `tmdb-key.txt`:

```sh
export TMDB_API_KEY="$(cat tmdb-key.txt)"
cargo run --locked
```

TMDb uses U.S. theatrical certifications for movies when available and U.S.
content ratings for TV. To use [OMDb](https://www.omdbapi.com/apikey.aspx) instead:

```sh
export OMDB_API_KEY="$(cat omdb-key.txt)"
cargo run --locked --no-default-features --features omdb
```

If both features are enabled, TMDb takes precedence. The same saved lists work
with both builds. A title saved with OMDb may initially appear unsaved in TMDb
search. Selecting it links the TMDb result to the existing list entry when the
IMDb IDs match, preserving its rating and order.

Open <http://127.0.0.1:8080>. Saved lists can be viewed, reordered, and edited
without catalog access. Search and new additions require the selected catalog.

| Environment variable | Purpose | Local default | Docker default |
| --- | --- | --- | --- |
| `OMDB_API_KEY` | Server-side key for OMDb | Unset | Unset |
| `TMDB_API_KEY` | Server-side TMDb API key or read access token | Unset | Unset |
| `BIND_ADDR` | HTTP listen address | `127.0.0.1:8080` | `0.0.0.0:8080` |
| `DATA_DIR` | Directory containing `lists.json` | `./data` | `/data` |
| `RUST_LOG` | Log filter | `info` | `info` |

Logs go to stderr (available via `docker logs` in Docker). At the default log
level, every OMDb request logs its full URL, including the API key. Failed
responses also log the HTTP status and body; successful responses are omitted.

## Docker

Build the Alpine image from source and run it with one published TCP port:

```sh
docker build -t nathans-movie-db .
export TMDB_API_KEY="$(cat tmdb-key.txt)"
docker run -d --name nathans-movie-db --restart unless-stopped \
  -p 8080:8080 -e TMDB_API_KEY \
  -v nathans-movie-db-data:/data nathans-movie-db
```

To build the OMDb image, add `--build-arg CATALOG=omdb` to `docker build` and
pass `-e OMDB_API_KEY` instead when running it.

Open `http://<server-address>:8080` from your home network. The app has no
authentication; anyone who can reach the port can edit the lists.

To back up the lists, copy `lists.json` from the data directory or use
`docker cp nathans-movie-db:/data/lists.json ./lists-backup.json` once a title
has been saved. Run one app instance per data directory.

## GitHub Actions and Docker Hub

Every push builds both catalog variants and runs Clippy, tests, and rustfmt. After
those pass, a separate job builds the default TMDb image from source on Alpine.
Only pushes to `main` publish the image to Docker Hub as
`<DOCKERHUB_USERNAME>/nathans-movie-db:latest`.

In **Settings → Secrets and variables → Actions**, set the repository variable
`DOCKERHUB_USERNAME` to your Docker Hub username and the repository secret
`DOCKERHUB_TOKEN` to a Docker Hub access token with write access to the
`nathans-movie-db` repository. The workflow does not use catalog credentials.

## Credits

This product uses the [TMDB API](https://www.themoviedb.org/) but is not endorsed
or certified by TMDB. OMDb title metadata is provided by [OMDb](https://www.omdbapi.com/) under
[CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/). The app bundles
[Bootswatch Darkly](https://bootswatch.com/darkly/) and Bootstrap, both MIT-licensed.
