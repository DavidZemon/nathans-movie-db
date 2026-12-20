#[cfg(not(any(feature = "tmdb", feature = "omdb")))]
compile_error!("Enable either the tmdb or omdb Cargo feature.");

#[cfg(all(feature = "omdb", not(feature = "tmdb")))]
pub use crate::omdb::{Omdb as Catalog, valid_imdb_id as valid_search_id};
#[cfg(feature = "tmdb")]
pub use crate::tmdb::{Tmdb as Catalog, valid_search_id};

#[cfg(feature = "tmdb")]
pub const KEY_ENV: &str = "TMDB_API_KEY";
#[cfg(all(feature = "omdb", not(feature = "tmdb")))]
pub const KEY_ENV: &str = "OMDB_API_KEY";

#[cfg(feature = "tmdb")]
pub const NAME: &str = "TMDb";
#[cfg(all(feature = "omdb", not(feature = "tmdb")))]
pub const NAME: &str = "OMDb";

pub struct SearchHit {
    pub poster: Option<String>,
    pub id: String,
    pub title: String,
    pub year: String,
}

#[derive(Debug, PartialEq)]
pub enum CatalogError {
    MissingKey,
    KeyRejected,
    LimitReached,
    NoResults,
    #[cfg(not(feature = "tmdb"))]
    TooManyResults,
    Unavailable,
}
