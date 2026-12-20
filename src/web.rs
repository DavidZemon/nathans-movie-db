use std::io;

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::store::{ListAction, Lists, Store, Title};

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    ratings: Vec<RatingLink>,
}

#[derive(Template)]
#[template(path = "list.html")]
struct ListPage {
    rating: RatingLink,
    titles: Vec<Title>,
}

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

pub fn app(store: Store) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/list", get(list))
        .route("/list/{imdb_id}", post(edit_list))
        .route("/assets/darkly.css", get(darkly))
        .with_state(store)
}

async fn home(State(store): State<Store>) -> Result<Response, WebError> {
    let ratings = store.read(rating_links)?;
    render(HomePage { ratings })
}

fn rating_links(lists: &Lists) -> Vec<RatingLink> {
    lists.keys().map(|name| RatingLink::new(name)).collect()
}

async fn list(
    State(store): State<Store>,
    Query(query): Query<ListQuery>,
) -> Result<Response, WebError> {
    let titles = store.read(|lists| lists.get(&query.rating).cloned())?;
    let Some(titles) = titles else {
        return Ok(Redirect::to("/").into_response());
    };
    render(ListPage {
        rating: RatingLink::new(&query.rating),
        titles,
    })
}

async fn edit_list(
    State(store): State<Store>,
    Path(imdb_id): Path<String>,
    Form(form): Form<EditForm>,
) -> Result<Redirect, WebError> {
    let rating = RatingLink::new(&form.rating);
    let exists =
        tokio::task::spawn_blocking(move || store.edit_list(&form.rating, &imdb_id, form.action))
            .await
            .map_err(io::Error::other)??;
    Ok(Redirect::to(if exists { &rating.href } else { "/" }))
}

async fn darkly() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/darkly.min.css"),
    )
}

fn render(template: impl Template) -> Result<Response, WebError> {
    Ok(Html(template.render().map_err(io::Error::other)?).into_response())
}

struct WebError(io::Error);

impl From<io::Error> for WebError {
    fn from(error: io::Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        eprintln!("App error: {}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.").into_response()
    }
}
