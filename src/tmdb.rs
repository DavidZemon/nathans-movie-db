use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    catalog::{CatalogError, SearchHit},
    store::Title,
};

pub struct Tmdb {
    client: Client,
    key: Option<String>,
    endpoint: String,
}

#[derive(Deserialize)]
struct SearchResults {
    results: Vec<MultiSearchHit>,
    total_pages: u32,
}

#[derive(Deserialize)]
#[serde(tag = "media_type")]
enum MultiSearchHit {
    #[serde(rename = "movie")]
    Movie {
        id: u64,
        title: String,
        release_date: Option<String>,
        poster_path: Option<String>,
    },
    #[serde(rename = "tv")]
    Tv {
        id: u64,
        name: String,
        first_air_date: Option<String>,
        poster_path: Option<String>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Details {
    title: Option<String>,
    name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    last_air_date: Option<String>,
    status: Option<String>,
    poster_path: Option<String>,
    external_ids: ExternalIds,
    release_dates: Option<RegionalResults<MovieRegion>>,
    content_ratings: Option<RegionalResults<TvRegion>>,
}

#[derive(Deserialize)]
struct ExternalIds {
    imdb_id: Option<String>,
}

#[derive(Deserialize)]
struct MovieCollection {
    belongs_to_collection: Option<Collection>,
}

#[derive(Deserialize)]
struct Collection {
    name: String,
}

#[derive(Deserialize)]
struct RegionalResults<T> {
    results: Vec<T>,
}

#[derive(Deserialize)]
struct MovieRegion {
    iso_3166_1: String,
    release_dates: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    certification: String,
    #[serde(rename = "type")]
    kind: u8,
}

#[derive(Deserialize)]
struct TvRegion {
    iso_3166_1: String,
    rating: String,
}

impl Tmdb {
    pub fn new(key: Option<String>) -> reqwest::Result<Self> {
        Ok(Self {
            client: Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            key: key
                .map(|key| key.trim().to_owned())
                .filter(|key| !key.is_empty()),
            endpoint: "https://api.themoviedb.org/3".into(),
        })
    }

    #[cfg(test)]
    pub fn with_test_endpoint(mut self, endpoint: String) -> Self {
        self.endpoint = endpoint;
        self
    }

    pub async fn search(
        &self,
        query: &str,
        page: u32,
    ) -> Result<(Vec<SearchHit>, bool), CatalogError> {
        let results: SearchResults = self
            .request(
                "search/multi",
                &[
                    ("query", query),
                    ("page", &page.to_string()),
                    ("include_adult", "false"),
                ],
            )
            .await?;
        let hits = results
            .results
            .into_iter()
            .filter_map(|hit| {
                let (kind, id, title, date, poster_path) = match hit {
                    MultiSearchHit::Movie {
                        id,
                        title,
                        release_date,
                        poster_path,
                    } => ("movie", id, title, release_date, poster_path),
                    MultiSearchHit::Tv {
                        id,
                        name,
                        first_air_date,
                        poster_path,
                    } => ("tv", id, name, first_air_date, poster_path),
                    MultiSearchHit::Other => return None,
                };
                Some(SearchHit {
                    poster: poster_url(poster_path.as_deref()),
                    id: format!("{kind}-{id}"),
                    title,
                    year: year(date.as_deref()).unwrap_or("Unknown year").into(),
                })
            })
            .collect();
        Ok((hits, page < 100 && page < results.total_pages))
    }

    pub async fn details(&self, id: &str) -> Result<(String, Title), CatalogError> {
        let (kind, number) = id.split_once('-').ok_or(CatalogError::NoResults)?;
        let append = if kind == "movie" {
            "external_ids,release_dates"
        } else {
            "external_ids,content_ratings"
        };
        let details: Details = self
            .request(
                &format!("{kind}/{number}"),
                &[("append_to_response", append)],
            )
            .await?;
        let rating = details.us_rating().unwrap_or("Unrated").to_owned();
        let start = year(
            details
                .release_date
                .as_deref()
                .or(details.first_air_date.as_deref()),
        );
        let end = year(details.last_air_date.as_deref());
        let display_year = match (start, end, details.status.as_deref()) {
            (Some(start), _, Some("Returning Series")) if kind == "tv" => format!("{start}–"),
            (Some(start), Some(end), _) if start != end => format!("{start}–{end}"),
            (start, _, _) => start.unwrap_or("Unknown year").to_owned(),
        };
        Ok((
            rating,
            Title {
                original_rating: None,
                is_tv: kind == "tv",
                imdb_id: details
                    .external_ids
                    .imdb_id
                    .filter(|id| {
                        id.strip_prefix("tt").is_some_and(|digits| {
                            (7..=12).contains(&digits.len())
                                && digits.bytes().all(|byte| byte.is_ascii_digit())
                        })
                    })
                    .unwrap_or_default(),
                tmdb_id: Some(id.into()),
                title: details
                    .title
                    .or(details.name)
                    .ok_or(CatalogError::Unavailable)?,
                year: display_year,
                poster: poster_url(details.poster_path.as_deref()),
            },
        ))
    }

    pub async fn collection_name(&self, movie_id: &str) -> Option<String> {
        let movie: MovieCollection = self.request(&format!("movie/{movie_id}"), &[]).await.ok()?;
        Some(movie.belongs_to_collection?.name)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        parameters: &[(&str, &str)],
    ) -> Result<T, CatalogError> {
        let key = self.key.as_deref().ok_or(CatalogError::MissingKey)?;
        let request = self
            .client
            .get(format!("{}/{path}", self.endpoint))
            .query(parameters);
        let request = if key.contains('.') {
            request.bearer_auth(key)
        } else {
            request.query(&[("api_key", key)])
        };
        let response = request.send().await.map_err(|error| {
            log::warn!("TMDb request failed for {path}: {}", error.without_url());
            CatalogError::Unavailable
        })?;
        let status = response.status();
        if !status.is_success() {
            log::warn!("TMDb request failed for {path}: {status}");
            return Err(match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => CatalogError::KeyRejected,
                StatusCode::TOO_MANY_REQUESTS => CatalogError::LimitReached,
                StatusCode::NOT_FOUND => CatalogError::NoResults,
                _ => CatalogError::Unavailable,
            });
        }
        response.json().await.map_err(|error| {
            log::warn!(
                "Could not read TMDb response for {path}: {}",
                error.without_url()
            );
            CatalogError::Unavailable
        })
    }
}

fn poster_url(path: Option<&str>) -> Option<String> {
    path.filter(|path| path.starts_with('/') && path.len() > 1)
        .map(|path| format!("https://image.tmdb.org/t/p/w185{path}"))
}

impl Details {
    fn us_rating(&self) -> Option<&str> {
        if let Some(regions) = &self.release_dates {
            return regions
                .results
                .iter()
                .filter(|region| region.iso_3166_1 == "US")
                .flat_map(|region| &region.release_dates)
                .filter(|release| !release.certification.trim().is_empty())
                .min_by_key(|release| match release.kind {
                    3 => 0,
                    2 => 1,
                    _ => 2,
                })
                .map(|release| release.certification.trim());
        }
        self.content_ratings
            .as_ref()?
            .results
            .iter()
            .filter(|region| region.iso_3166_1 == "US")
            .map(|region| region.rating.trim())
            .find(|rating| !rating.is_empty())
    }
}

fn year(date: Option<&str>) -> Option<&str> {
    date?
        .get(..4)
        .filter(|year| year.bytes().all(|byte| byte.is_ascii_digit()))
}

pub fn valid_search_id(id: &str) -> bool {
    id.split_once('-').is_some_and(|(kind, number)| {
        matches!(kind, "movie" | "tv")
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && number.parse::<u64>().is_ok_and(|number| number > 0)
    })
}
