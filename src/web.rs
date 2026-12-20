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
    omdb::{Omdb, OmdbError, SearchHit, valid_imdb_id},
    store::{ListAction, Lists, Store, Title, saved_rating},
};

#[derive(Clone)]
struct AppState {
    store: Store,
    omdb: Arc<Omdb>,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    ratings: Vec<RatingLink>,
}

#[derive(Template)]
#[template(path = "ratings.html")]
struct RatingButtons {
    ratings: Vec<RatingLink>,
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
    titles: Vec<Title>,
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
struct SearchQuery {
    q: String,
    page: Option<u32>,
}

#[derive(Serialize)]
struct SearchUpdate {
    rating: Option<RatingLink>,
    rating_buttons: String,
}

pub fn app(store: Store, omdb: Omdb) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/search", get(search))
        .route("/saved/{imdb_id}", post(save).delete(remove))
        .route("/list", get(list))
        .route("/list/{imdb_id}", post(edit_list))
        .route("/assets/darkly.css", get(darkly))
        .route("/assets/search.js", get(search_js))
        .with_state(AppState {
            store,
            omdb: Arc::new(omdb),
        })
}

async fn home(State(state): State<AppState>) -> Result<Response, WebError> {
    let ratings = state.store.read(rating_links)?;
    render(HomePage { ratings })
}

fn rating_links(lists: &Lists) -> Vec<RatingLink> {
    lists.keys().map(|name| RatingLink::new(name)).collect()
}

async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Response, WebError> {
    let titles = state
        .store
        .read(|lists| lists.get(&query.rating).cloned())?;
    let Some(titles) = titles else {
        return Ok(Redirect::to("/").into_response());
    };
    render(ListPage {
        rating: RatingLink::new(&query.rating),
        titles,
    })
}

async fn edit_list(
    State(state): State<AppState>,
    Path(imdb_id): Path<String>,
    Form(form): Form<EditForm>,
) -> Result<Redirect, WebError> {
    let rating = RatingLink::new(&form.rating);
    let exists = tokio::task::spawn_blocking(move || {
        state.store.edit_list(&form.rating, &imdb_id, form.action)
    })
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
            "Invalid search.",
        ));
    }
    let (hits, more) = state.omdb.search(term, page).await?;
    let results = state.store.read(|lists| {
        hits.into_iter()
            .map(|hit| SearchResult {
                rating: saved_rating(lists, &hit.imdb_id).map(RatingLink::new),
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
    Path(imdb_id): Path<String>,
) -> Result<Json<SearchUpdate>, WebError> {
    if !valid_imdb_id(&imdb_id) {
        return Err(WebError::Message(
            StatusCode::BAD_REQUEST,
            "Invalid IMDb ID.",
        ));
    }
    if !state
        .store
        .read(|lists| saved_rating(lists, &imdb_id).is_some())?
    {
        let (rating, title) = state.omdb.details(&imdb_id).await?;
        let store = state.store.clone();
        tokio::task::spawn_blocking(move || store.add(rating, title))
            .await
            .map_err(io::Error::other)??;
    }
    search_update(&state.store, &imdb_id)
}

async fn remove(
    State(state): State<AppState>,
    Path(imdb_id): Path<String>,
) -> Result<Json<SearchUpdate>, WebError> {
    let store = state.store.clone();
    let removed_id = imdb_id.clone();
    tokio::task::spawn_blocking(move || store.remove(&removed_id))
        .await
        .map_err(io::Error::other)??;
    search_update(&state.store, &imdb_id)
}

fn search_update(store: &Store, imdb_id: &str) -> Result<Json<SearchUpdate>, WebError> {
    let (rating, ratings) = store.read(|lists| {
        (
            saved_rating(lists, imdb_id).map(RatingLink::new),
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

fn render(template: impl Template) -> Result<Response, WebError> {
    Ok(Html(template.render().map_err(io::Error::other)?).into_response())
}

enum WebError {
    Internal(io::Error),
    Message(StatusCode, &'static str),
}

impl From<io::Error> for WebError {
    fn from(error: io::Error) -> Self {
        Self::Internal(error)
    }
}

impl From<OmdbError> for WebError {
    fn from(error: OmdbError) -> Self {
        let (status, message) = match error {
            OmdbError::MissingKey => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Set OMDB_API_KEY on the server to search OMDb.",
            ),
            OmdbError::KeyRejected => (StatusCode::BAD_GATEWAY, "OMDb rejected the API key."),
            OmdbError::LimitReached => (
                StatusCode::TOO_MANY_REQUESTS,
                "The OMDb request limit was reached.",
            ),
            OmdbError::NoResults => (StatusCode::NOT_FOUND, "OMDb could not find this title."),
            OmdbError::TooManyResults => (
                StatusCode::BAD_REQUEST,
                "Too many matches. Try a more specific title.",
            ),
            OmdbError::Unavailable => (
                StatusCode::BAD_GATEWAY,
                "OMDb is unavailable. Try again shortly.",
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
    async fn search_marks_saved_titles_and_removing_the_last_clears_the_list()
    -> Result<(), Box<dyn std::error::Error>> {
        let omdb_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}/", omdb_listener.local_addr()?);
        let mock = Router::new().route("/", get(mock_omdb));
        tokio::spawn(async move { axum::serve(omdb_listener, mock).await });

        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path().into())?;
        let omdb = Omdb::new(Some("test-key".into()))?.with_test_endpoint(endpoint);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move { axum::serve(listener, app(store, omdb)).await });

        let client = reqwest::Client::new();
        let search = format!("{base}/search?q=Example");
        let saved = format!("{base}/saved/tt1234567");
        let results = client
            .get(&search)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(results.contains("Example (2020)"));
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
        let list = client
            .get(format!("{base}/list?rating=PG"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert!(list.contains("https://www.imdb.com/title/tt1234567/"));
        assert!(list.contains("https://example.com/poster.jpg"));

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

    async fn mock_omdb(
        Query(query): Query<std::collections::BTreeMap<String, String>>,
    ) -> Json<Value> {
        assert_eq!(query["apikey"], "test-key");
        let mut title =
            json!({ "Title": "Example", "Year": "2020", "imdbID": "tt1234567", "Type": "movie" });
        if query.contains_key("s") {
            Json(json!({ "Response": "True", "Search": [title], "totalResults": "1" }))
        } else {
            assert_eq!(query["i"], "tt1234567");
            title["Response"] = json!("True");
            title["Rated"] = json!("PG");
            title["Poster"] = json!("https://example.com/poster.jpg");
            Json(title)
        }
    }
}
