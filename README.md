Nathan's Movie DB
=================

A watchlist for movies and TV shows, with one manually ordered list per content
rating. Search OMDb by title and click a match to add it. The search result
shows which list it belongs to and offers links to view that list or remove the
title. Within a list, use **Up** and **Down** to set the viewing order. Each
title links to IMDb and shows a poster when OMDb provides one.

Lists are created on the first add and disappear when their last title is
removed. Movie and TV ratings are separate (for example, `PG` and `TV-PG`), and
titles without a content rating go in **Unrated**.

## Local use

Install [rustup](https://rustup.rs/) to use the Rust version pinned in
`rust-toolchain.toml`. OMDb requires an [API key](https://www.omdbapi.com/apikey.aspx);
the free tier allows 1,000 requests per day. If your key is in `omdb-key.txt`:

```sh
export OMDB_API_KEY="$(cat omdb-key.txt)"
cargo run --locked
```

Open <http://127.0.0.1:8080>. Saved lists can be viewed, reordered, and edited
without OMDb access. Search and new additions require OMDb.

| Environment variable | Purpose | Local default | Docker default |
| --- | --- | --- | --- |
| `OMDB_API_KEY` | Server-side key for OMDb | Unset | Unset |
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
export OMDB_API_KEY="$(cat omdb-key.txt)"
docker run -d --name nathans-movie-db --restart unless-stopped \
  -p 8080:8080 -e OMDB_API_KEY \
  -v nathans-movie-db-data:/data nathans-movie-db
```

Open `http://<server-address>:8080` from your home network. The app has no
authentication; anyone who can reach the port can edit the lists.

To back up the lists, copy `lists.json` from the data directory or use
`docker cp nathans-movie-db:/data/lists.json ./lists-backup.json` once a title
has been saved. Run one app instance per data directory.

## GitHub Actions and Docker Hub

Every push runs the Rust build, Clippy, tests, and formatting check. After those
pass, a separate job builds the release binary inside the Alpine Docker build.
Only pushes to `main` publish the image to Docker Hub as
`<DOCKERHUB_USERNAME>/nathans-movie-db:latest`.

In **Settings → Secrets and variables → Actions**, set the repository variable
`DOCKERHUB_USERNAME` to your Docker Hub username and the repository secret
`DOCKERHUB_TOKEN` to a Docker Hub access token with write access to the
`nathans-movie-db` repository. The workflow does not use your OMDb key.

## Credits

Title metadata is provided by [OMDb](https://www.omdbapi.com/) under
[CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/). The app bundles
[Bootswatch Darkly](https://bootswatch.com/darkly/) and Bootstrap, both MIT-licensed.
