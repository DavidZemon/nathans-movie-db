use std::{io, sync::Arc};

use askama::Template;
use axum::{
    Form, Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Catalog, CatalogError, KEY_ENV, NAME, SearchHit, valid_search_id},
    store::{ListAction, ListEntry, Lists, Store, Title, maturity, saved_rating},
};

#[derive(Clone)]
struct AppState {
    store: Store,
    catalog: Arc<Catalog>,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    ratings: Vec<RatingRow>,
}

#[derive(Template)]
#[template(path = "ratings.html")]
struct RatingButtons {
    ratings: Vec<RatingRow>,
}

struct RatingRow {
    label: &'static str,
    links: Vec<RatingLink>,
}

#[derive(Template)]
#[template(path = "search.html")]
struct SearchPage {
    results: Vec<SearchResult>,
    next_page: Option<u32>,
}

struct SearchResult {
    hit: SearchHit,
    rating: Option<RatingLink>,
}

#[derive(Template)]
#[template(path = "list.html")]
struct ListPage {
    rating: RatingLink,
    entries: Vec<ListEntry>,
}

#[derive(Template)]
#[template(path = "merge.html")]
struct MergePage {
    rating: RatingLink,
    movie: Title,
    query: String,
    series: Vec<String>,
    suggested: String,
    linked: bool,
}

#[derive(Serialize)]
struct RatingLink {
    name: String,
    href: String,
}

impl RatingLink {
    fn new(name: &str) -> Self {
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("rating", name)
            .finish();
        Self {
            name: name.into(),
            href: format!("/list?{query}"),
        }
    }
}

#[derive(Deserialize)]
struct ListQuery {
    rating: String,
}

#[derive(Deserialize)]
struct EditForm {
    rating: String,
    action: ListAction,
}

#[derive(Deserialize)]
struct SeriesMoveForm {
    rating: String,
    title: String,
    action: ListAction,
}

#[derive(Deserialize)]
struct UnlinkForm {
    rating: String,
}

#[derive(Deserialize)]
struct MergeQuery {
    rating: String,
    id: String,
    q: Option<String>,
}

#[derive(Deserialize)]
struct MergeForm {
    rating: String,
    id: String,
    title: String,
    action: MergeAction,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum MergeAction {
    Create,
    Existing,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    page: Option<u32>,
}

#[derive(Serialize)]
struct SearchUpdate {
    rating: Option<RatingLink>,
    rating_buttons: String,
}

pub fn app(store: Store, catalog: Catalog) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/search", get(search))
        .route("/saved/{id}", post(save).delete(remove))
        .route("/list", get(list))
        .route("/list/{id}", post(edit_list))
        .route("/series/move", post(move_series))
        .route("/series/unlink/{id}", post(unlink))
        .route("/merge", get(merge_page).post(merge))
        .route("/assets/darkly.css", get(darkly))
        .route("/assets/search.js", get(search_js))
        .route("/assets/list.js", get(list_js))
        .with_state(AppState {
            store,
            catalog: Arc::new(catalog),
        })
}

async fn home(State(state): State<AppState>) -> Result<Response, WebError> {
    let ratings = state.store.read(rating_links)?;
    render(HomePage { ratings })
}

fn rating_links(lists: &Lists) -> Vec<RatingRow> {
    let mut movies = Vec::new();
    let mut tv = Vec::new();
    for (rating, entries) in lists {
        if rating.to_ascii_uppercase().starts_with("TV-") {
            tv.push(RatingLink::new(rating));
            continue;
        }
        let titles = || entries.iter().flat_map(ListEntry::titles);
        if titles().any(Title::can_merge) {
            movies.push(RatingLink::new(rating));
        }
        if titles().any(|title| !title.can_merge()) {
            tv.push(RatingLink::new(rating));
        }
    }
    movies.sort_by_key(|link| maturity(&link.name));
    tv.sort_by_key(|link| match link.name.to_ascii_uppercase().as_str() {
        "TV-Y" => 0,
        "TV-Y7" => 1,
        "TV-Y7-FV" => 2,
        "TV-G" => 3,
        "TV-PG" => 4,
        "TV-14" => 5,
        "TV-MA" => 6,
        _ => 7,
    });
    [("Movies", movies), ("TV shows", tv)]
        .into_iter()
        .filter(|(_, links)| !links.is_empty())
        .map(|(label, links)| RatingRow { label, links })
        .collect()
}

async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Response, WebError> {
    let entries = state
        .store
        .read(|lists| lists.get(&query.rating).cloned())?;
    let Some(entries) = entries else {
        return Ok(Redirect::to("/").into_response());
    };
    render(ListPage {
        rating: RatingLink::new(&query.rating),
        entries,
    })
}

async fn move_series(
    State(state): State<AppState>,
    Form(form): Form<SeriesMoveForm>,
) -> Result<Redirect, WebError> {
    let rating = RatingLink::new(&form.rating);
    let exists = tokio::task::spawn_blocking(move || {
        state
            .store
            .move_series(&form.rating, &form.title, form.action)
    })
    .await
    .map_err(io::Error::other)??;
    Ok(Redirect::to(if exists { &rating.href } else { "/" }))
}

async fn unlink(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Form(form): Form<UnlinkForm>,
) -> Result<Redirect, WebError> {
    let destination = tokio::task::spawn_blocking(move || state.store.unlink(&form.rating, &id))
        .await
        .map_err(io::Error::other)??;
    let Some(rating) = destination else {
        return Err(WebError::Message(
            StatusCode::NOT_FOUND,
            "Movie not found in a series in this list.".into(),
        ));
    };
    Ok(Redirect::to(&RatingLink::new(&rating).href))
}

async fn merge_page(
    State(state): State<AppState>,
    Query(query): Query<MergeQuery>,
) -> Result<Response, WebError> {
    let term = query.q.as_deref().unwrap_or_default().trim().to_lowercase();
    let (movie, linked, series) = state.store.read(|lists| {
        let found = lists
            .get(&query.rating)
            .into_iter()
            .flatten()
            .find_map(|entry| {
                entry
                    .titles()
                    .iter()
                    .find(|movie| movie.id() == query.id && movie.can_merge())
                    .map(|movie| (movie.clone(), entry.series_title().is_some()))
            });
        let mut series: Vec<_> = lists
            .values()
            .flatten()
            .filter_map(ListEntry::series_title)
            .filter(|title| title.to_lowercase().contains(&term))
            .map(str::to_owned)
            .collect();
        series.sort_by_key(|title| title.to_lowercase());
        series.dedup_by(|left, right| left.to_lowercase() == right.to_lowercase());
        let (movie, linked) = found.map_or((None, false), |(movie, linked)| (Some(movie), linked));
        (movie, linked, series)
    })?;
    let Some(movie) = movie else {
        return Err(WebError::Message(
            StatusCode::NOT_FOUND,
            "Movie not found in this list.".into(),
        ));
    };
    let suggested = String::new();
    #[cfg(feature = "tmdb")]
    let suggested = if query.q.is_none()
        && let Some(number) = movie
            .tmdb_id
            .as_deref()
            .and_then(|id| id.strip_prefix("movie-"))
        && number.parse::<u64>().is_ok()
        && let Some(name) = state.catalog.collection_name(number).await
    {
        let short_name = name.strip_suffix(" Collection").unwrap_or(&name);
        series
            .iter()
            .find(|title| {
                title.eq_ignore_ascii_case(short_name) || title.eq_ignore_ascii_case(&name)
            })
            .cloned()
            .unwrap_or_else(|| short_name.to_owned())
    } else {
        suggested
    };
    render(MergePage {
        rating: RatingLink::new(&query.rating),
        movie,
        query: query.q.unwrap_or_default(),
        series,
        suggested,
        linked,
    })
}

async fn merge(
    State(state): State<AppState>,
    Form(form): Form<MergeForm>,
) -> Result<Redirect, WebError> {
    let create = matches!(form.action, MergeAction::Create);
    let name = form.title.trim();
    if create
        && (name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control))
    {
        return Err(WebError::Message(
            StatusCode::BAD_REQUEST,
            "Enter a series title of up to 120 characters.".into(),
        ));
    }
    let merged = tokio::task::spawn_blocking(move || {
        state.store.merge(
            &form.rating,
            &form.id,
            if create {
                form.title.trim()
            } else {
                &form.title
            },
            create,
        )
    })
    .await
    .map_err(io::Error::other)??;
    let Some(rating) = merged else {
        return Err(WebError::Message(
            StatusCode::NOT_FOUND,
            "The movie or series could not be found.".into(),
        ));
    };
    Ok(Redirect::to(&RatingLink::new(&rating).href))
}

async fn edit_list(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Form(form): Form<EditForm>,
) -> Result<Redirect, WebError> {
    let rating = RatingLink::new(&form.rating);
    let exists =
        tokio::task::spawn_blocking(move || state.store.edit_list(&form.rating, &id, form.action))
            .await
            .map_err(io::Error::other)??;
    Ok(Redirect::to(if exists { &rating.href } else { "/" }))
}

async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Response, WebError> {
    let page = query.page.unwrap_or(1);
    let term = query.q.trim();
    if term.is_empty() || term.chars().count() > 120 || !(1..=100).contains(&page) {
        return Err(WebError::Message(
            StatusCode::BAD_REQUEST,
            "Invalid search.".into(),
        ));
    }
    let (hits, more) = state.catalog.search(term, page).await?;
    let results = state.store.read(|lists| {
        hits.into_iter()
            .map(|hit| SearchResult {
                rating: saved_rating(lists, &hit.id).map(RatingLink::new),
                hit,
            })
            .collect()
    })?;
    render(SearchPage {
        results,
        next_page: more.then_some(page + 1),
    })
}

async fn save(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SearchUpdate>, WebError> {
    if !valid_search_id(&id) {
        return Err(WebError::Message(
            StatusCode::BAD_REQUEST,
            "Invalid title ID.".into(),
        ));
    }
    if !state
        .store
        .read(|lists| saved_rating(lists, &id).is_some())?
    {
        let (rating, title) = state.catalog.details(&id).await?;
        let store = state.store.clone();
        tokio::task::spawn_blocking(move || store.add(rating, title))
            .await
            .map_err(io::Error::other)??;
    }
    search_update(&state.store, &id)
}

async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SearchUpdate>, WebError> {
    let store = state.store.clone();
    let removed_id = id.clone();
    tokio::task::spawn_blocking(move || store.remove(&removed_id))
        .await
        .map_err(io::Error::other)??;
    search_update(&state.store, &id)
}

fn search_update(store: &Store, id: &str) -> Result<Json<SearchUpdate>, WebError> {
    let (rating, ratings) = store.read(|lists| {
        (
            saved_rating(lists, id).map(RatingLink::new),
            rating_links(lists),
        )
    })?;
    let rating_buttons = RatingButtons { ratings }
        .render()
        .map_err(io::Error::other)?;
    Ok(Json(SearchUpdate {
        rating,
        rating_buttons,
    }))
}

async fn darkly() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/darkly.min.css"),
    )
}

async fn search_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/search.js"),
    )
}

async fn list_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/list.js"),
    )
}

fn render(template: impl Template) -> Result<Response, WebError> {
    Ok(Html(template.render().map_err(io::Error::other)?).into_response())
}

enum WebError {
    Internal(io::Error),
    Message(StatusCode, String),
}

impl From<io::Error> for WebError {
    fn from(error: io::Error) -> Self {
        Self::Internal(error)
    }
}

impl From<CatalogError> for WebError {
    fn from(error: CatalogError) -> Self {
        let (status, message) = match error {
            CatalogError::MissingKey => (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("Set {KEY_ENV} on the server to search {NAME}."),
            ),
            CatalogError::KeyRejected => (
                StatusCode::BAD_GATEWAY,
                format!("{NAME} rejected the API key."),
            ),
            CatalogError::LimitReached => (
                StatusCode::TOO_MANY_REQUESTS,
                format!("The {NAME} request limit was reached."),
            ),
            CatalogError::NoResults => (
                StatusCode::NOT_FOUND,
                format!("{NAME} could not find this title."),
            ),
            #[cfg(not(feature = "tmdb"))]
            CatalogError::TooManyResults => (
                StatusCode::BAD_REQUEST,
                "Too many matches. Try a more specific title.".into(),
            ),
            CatalogError::Unavailable => (
                StatusCode::BAD_GATEWAY,
                format!("{NAME} is unavailable. Try again shortly."),
            ),
        };
        Self::Message(status, message)
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        match self {
            Self::Internal(error) => {
                log::error!("App error: {error}");
                (StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.").into_response()
            }
            Self::Message(status, message) => (status, message).into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn series_controls_and_unlink_work_through_the_web()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        std::fs::write(
            directory.path().join("lists.json"),
            r#"{"PG-13":[
            {"type":"Item","imdb_id":"tt0000000","title":"Standalone","year":"2000"},
            {"type":"Series","title":"Example Series","entries":[
                {"imdb_id":"tt0000001","title":"First","year":"2001","original_rating":"PG"},
                {"imdb_id":"tt0000002","title":"Second","year":"2002","original_rating":"PG-13"}]}]}"#,
        )?;
        let store = Store::open(directory.path().into())?;
        let catalog = Catalog::new(None)?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move { axum::serve(listener, app(store, catalog)).await });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let page = client
            .get(format!("{base}/list?rating=PG-13"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(page.contains("First (2001) · PG"));
        assert!(page.contains("Second (2002) · PG-13"));
        assert!(page.contains("target=\"_blank\" rel=\"noopener noreferrer\""));
        assert!(page.contains(">Link</button>"));
        assert!(page.contains(">Re-link</button>"));
        assert_eq!(page.matches(">Unlink</button>").count(), 2);
        let details_end = page.find("</details>").unwrap();
        assert!(page.find("action=\"/series/move\"").unwrap() > details_end);
        let link_page = client
            .get(format!("{base}/merge?rating=PG-13&id=tt0000000&q=Example"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(link_page.contains("<h1>Link Standalone"));
        assert!(link_page.contains("Link to Example Series"));
        let relink_page = client
            .get(format!("{base}/merge?rating=PG-13&id=tt0000001&q=Example"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(relink_page.contains("<h1>Re-link First"));
        assert!(relink_page.contains("Re-link to Example Series"));
        let response = client
            .post(format!("{base}/series/unlink/tt0000001"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body("rating=PG-13")
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/list?rating=PG");
        let missing = client
            .post(format!("{base}/series/unlink/tt0000001"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body("rating=PG-13")
            .send()
            .await?;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        Ok(())
    }

    #[test]
    fn groups_rating_buttons_and_orders_each_row_by_maturity() -> serde_json::Result<()> {
        let movie = json!({"type":"Item", "imdb_id":"tt1234567", "title":"Example", "year":"2020"});
        let lists: Lists = serde_json::from_value(json!({
            "R": [movie], "G": [movie], "PG-13": [movie], "PG": [movie],
            "TV-MA": [movie], "TV-Y7": [movie], "TV-Y": [movie], "TV-G": [movie]
        }))?;
        let rows = rating_links(&lists);
        let names = |row: &RatingRow| {
            row.links
                .iter()
                .map(|link| link.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&rows[0]), ["G", "PG", "PG-13", "R"]);
        assert_eq!(names(&rows[1]), ["TV-Y", "TV-Y7", "TV-G", "TV-MA"]);
        Ok(())
    }

    #[tokio::test]
    async fn search_marks_saved_titles_and_removing_the_last_clears_the_list()
    -> Result<(), Box<dyn std::error::Error>> {
        let provider_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", provider_listener.local_addr()?);
        #[cfg(not(feature = "tmdb"))]
        let mock = Router::new().route("/", get(mock_omdb));
        #[cfg(feature = "tmdb")]
        let mock = Router::new()
            .route("/search/multi", get(|| async { Json(json!({
                "results": [{"id": 42, "media_type": "movie", "title": "Example", "release_date": "2020-01-01", "poster_path": "/poster.jpg"},
                            {"id": 43, "media_type": "person", "name": "Ignored Person"}], "total_pages": 1
            })) }))
            .route("/movie/42", get(|| async { Json(json!({
                "title": "Example", "release_date": "2020-01-01", "poster_path": "/poster.jpg",
                "external_ids": {"imdb_id": "tt1234567"},
                "release_dates": {"results": [{"iso_3166_1": "GB", "release_dates": [{"certification": "12", "type": 3}]},
                    {"iso_3166_1": "US", "release_dates": [{"certification": "G", "type": 4}, {"certification": "PG", "type": 3}]}]}
            })) }));
        tokio::spawn(async move { axum::serve(provider_listener, mock).await });

        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path().into())?;
        let catalog = Catalog::new(Some("test-key".into()))?.with_test_endpoint(endpoint);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move { axum::serve(listener, app(store, catalog)).await });

        let client = reqwest::Client::new();
        let search = format!("{base}/search?q=Example");
        #[cfg(feature = "tmdb")]
        let saved = format!("{base}/saved/movie-42");
        #[cfg(not(feature = "tmdb"))]
        let saved = format!("{base}/saved/tt1234567");
        let results = client
            .get(&search)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(results.contains("Example (2020)"));
        assert!(results.contains("<img src=\"https://"));
        assert!(results.contains("/poster.jpg\""));
        assert!(!results.contains("Ignored Person"));
        assert!(!results.contains("In PG"));

        let added: Value = client
            .post(&saved)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(added["rating"]["name"], "PG");
        let results = client
            .get(&search)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(results.contains("In PG"));
        assert!(results.contains("/poster.jpg\""));
        let list = client
            .get(format!("{base}/list?rating=PG"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(list.contains("https://www.imdb.com/title/tt1234567/"));
        assert!(list.contains("/poster.jpg"));

        let removed: Value = client
            .delete(&saved)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert!(removed["rating"].is_null());
        assert!(
            removed["rating_buttons"]
                .as_str()
                .unwrap()
                .contains("No lists yet")
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(directory.path().join("lists.json"))?)?,
            json!({})
        );
        Ok(())
    }

    #[cfg(not(feature = "tmdb"))]
    async fn mock_omdb(
        Query(query): Query<std::collections::BTreeMap<String, String>>,
    ) -> Json<Value> {
        assert_eq!(query["apikey"], "test-key");
        let mut title = json!({ "Title": "Example", "Year": "2020", "imdbID": "tt1234567",
            "Type": "movie", "Poster": "https://example.com/poster.jpg" });
        if query.contains_key("s") {
            Json(json!({ "Response": "True", "Search": [title], "totalResults": "1" }))
        } else {
            assert_eq!(query["i"], "tt1234567");
            title["Response"] = json!("True");
            title["Rated"] = json!("PG");
            Json(title)
        }
    }
}
