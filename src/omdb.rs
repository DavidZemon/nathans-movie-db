use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    catalog::{CatalogError as OmdbError, SearchHit},
    store::Title,
};

pub struct Omdb {
    client: Client,
    key: Option<String>,
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OmdbHit {
    pub title: String,
    pub year: String,
    #[serde(rename = "imdbID")]
    pub imdb_id: String,
    #[serde(rename = "Type")]
    kind: String,
    poster: Option<String>,
}

#[derive(Deserialize)]
struct SearchResults {
    #[serde(rename = "Search")]
    hits: Vec<OmdbHit>,
    #[serde(rename = "totalResults")]
    total: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Details {
    #[serde(flatten)]
    hit: OmdbHit,
    rated: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "Response")]
enum Reply<T> {
    True {
        #[serde(flatten)]
        data: T,
    },
    False {
        #[serde(rename = "Error")]
        error: String,
    },
}

impl Omdb {
    pub fn new(key: Option<String>) -> reqwest::Result<Self> {
        Ok(Self {
            client: Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            key: key
                .map(|key| key.trim().to_owned())
                .filter(|key| !key.is_empty()),
            endpoint: "https://www.omdbapi.com/".into(),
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
    ) -> Result<(Vec<SearchHit>, bool), OmdbError> {
        let results: SearchResults = match self
            .request(&[("s", query), ("page", &page.to_string())])
            .await
        {
            Err(OmdbError::NoResults) => return Ok((Vec::new(), false)),
            reply => reply?,
        };
        let more = page < 100
            && results
                .total
                .parse::<u32>()
                .is_ok_and(|total| total > page * 10);
        let hits = results
            .hits
            .into_iter()
            .filter(OmdbHit::supported)
            .map(|hit| SearchHit {
                poster: https_poster(hit.poster),
                id: hit.imdb_id,
                title: hit.title,
                year: hit.year,
            })
            .collect();
        Ok((hits, more))
    }

    pub async fn details(&self, imdb_id: &str) -> Result<(String, Title), OmdbError> {
        let details: Details = self.request(&[("i", imdb_id)]).await?;
        if details.hit.imdb_id != imdb_id || !details.hit.supported() {
            return Err(OmdbError::NoResults);
        }
        Ok(details.into_title())
    }

    async fn request<T: DeserializeOwned>(
        &self,
        parameters: &[(&str, &str)],
    ) -> Result<T, OmdbError> {
        let key = self.key.as_deref().ok_or(OmdbError::MissingKey)?;
        let request = self
            .client
            .get(&self.endpoint)
            .query(&[("apikey", key)])
            .query(parameters)
            .build()
            .map_err(|error| {
                log::warn!("Could not build OMDb request: {error}");
                OmdbError::Unavailable
            })?;
        let url = request.url().clone();
        log::info!("OMDb request: {} {url}", request.method());
        let response = self.client.execute(request).await.map_err(|error| {
            log::warn!("OMDb request failed for {url}: {error}");
            OmdbError::Unavailable
        })?;
        let status = response.status();
        let body = response.bytes().await;
        let reply = body
            .as_deref()
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Reply<T>>(bytes).ok());
        let failure = match reply {
            Some(Reply::True { data }) if status.is_success() => return Ok(data),
            _ if status == StatusCode::TOO_MANY_REQUESTS => OmdbError::LimitReached,
            Some(Reply::False { error })
                if error.eq_ignore_ascii_case("Request limit reached!") =>
            {
                OmdbError::LimitReached
            }
            _ if status == StatusCode::UNAUTHORIZED => OmdbError::KeyRejected,
            Some(Reply::False { error })
                if error.eq_ignore_ascii_case("Movie not found!")
                    || error.eq_ignore_ascii_case("Series not found!") =>
            {
                OmdbError::NoResults
            }
            Some(Reply::False { error }) if error.eq_ignore_ascii_case("Too many results.") => {
                OmdbError::TooManyResults
            }
            _ => OmdbError::Unavailable,
        };
        match body {
            Ok(bytes) => log::warn!(
                "OMDb response failed for {url}: {status} ({failure:?}); body: {:?}",
                String::from_utf8_lossy(&bytes)
            ),
            Err(error) => log::warn!(
                "OMDb response failed for {url}: {status} ({failure:?}); could not read body: {error}"
            ),
        }
        Err(failure)
    }
}

impl OmdbHit {
    fn supported(&self) -> bool {
        matches!(self.kind.as_str(), "movie" | "series") && valid_imdb_id(&self.imdb_id)
    }
}

impl Details {
    fn into_title(self) -> (String, Title) {
        let rating = self.rated.as_deref().map(str::trim).unwrap_or_default();
        let rating = match rating.to_ascii_uppercase().as_str() {
            "" | "N/A" | "NOT RATED" | "UNRATED" => "Unrated",
            _ => rating,
        };
        let poster = https_poster(self.hit.poster);
        (
            rating.into(),
            Title {
                original_rating: None,
                is_tv: self.hit.kind == "series",
                imdb_id: self.hit.imdb_id,
                tmdb_id: None,
                title: self.hit.title,
                year: self.hit.year,
                poster,
            },
        )
    }
}

fn https_poster(poster: Option<String>) -> Option<String> {
    poster.filter(|value| {
        reqwest::Url::parse(value).is_ok_and(|url| url.scheme() == "https" && url.has_host())
    })
}

pub fn valid_imdb_id(id: &str) -> bool {
    id.strip_prefix("tt").is_some_and(|digits| {
        (7..=12).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_series_rating_and_ignores_missing_metadata() -> serde_json::Result<()> {
        for (rated, expected) in [
            ("TV-PG", "TV-PG"),
            ("Not Rated", "Unrated"),
            ("N/A", "Unrated"),
        ] {
            let reply: Reply<Details> = serde_json::from_value(serde_json::json!({
                "Title": "A TV Show", "Year": "2015–2020", "imdbID": "tt12345678", "Type": "series",
                "Rated": rated, "Poster": "N/A", "Response": "True"
            }))?;
            let Reply::True { data } = reply else {
                panic!("expected a title")
            };
            assert!(data.hit.supported());
            let (rating, title) = data.into_title();
            assert_eq!(rating, expected);
            assert_eq!(title.year, "2015–2020");
            assert_eq!(title.poster, None);
        }
        Ok(())
    }
}
