use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Title {
    pub imdb_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmdb_id: Option<String>,
    pub title: String,
    pub year: String,
    pub poster: Option<String>,
}

impl Title {
    pub fn id(&self) -> &str {
        if self.imdb_id.is_empty() {
            self.tmdb_id.as_deref().unwrap_or_default()
        } else {
            &self.imdb_id
        }
    }

    fn matches(&self, id: &str) -> bool {
        self.id() == id || self.tmdb_id.as_deref() == Some(id)
    }

    pub fn tmdb_url(&self) -> Option<String> {
        let (kind, id) = self.tmdb_id.as_deref()?.split_once('-')?;
        Some(format!("https://www.themoviedb.org/{kind}/{id}"))
    }
}

pub type Lists = BTreeMap<String, Vec<Title>>;

pub fn saved_rating<'a>(lists: &'a Lists, id: &str) -> Option<&'a str> {
    lists.iter().find_map(|(rating, titles)| {
        titles
            .iter()
            .any(|title| title.matches(id))
            .then_some(rating.as_str())
    })
}

#[derive(Clone)]
pub struct Store(Arc<StoreInner>);

struct StoreInner {
    path: PathBuf,
    lists: Mutex<Lists>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListAction {
    Up,
    Down,
    Remove,
}

impl Store {
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let path = dir.join("lists.json");
        let mut lists: Lists = match File::open(&path) {
            Ok(file) => serde_json::from_reader(io::BufReader::new(file))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Lists::new(),
            Err(error) => return Err(error),
        };
        lists.retain(|_, titles| !titles.is_empty());
        Ok(Self(Arc::new(StoreInner {
            path,
            lists: Mutex::new(lists),
        })))
    }

    pub fn read<T>(&self, read: impl FnOnce(&Lists) -> T) -> io::Result<T> {
        let lists = self
            .0
            .lists
            .lock()
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(read(&lists))
    }

    pub fn edit_list(&self, rating: &str, id: &str, action: ListAction) -> io::Result<bool> {
        self.edit(|lists| {
            let Some(titles) = lists.get_mut(rating) else {
                return (false, false);
            };
            let Some(index) = titles.iter().position(|title| title.matches(id)) else {
                return (true, false);
            };
            let direction = match action {
                ListAction::Up => index.checked_sub(1),
                ListAction::Down => Some(index + 1).filter(|next| *next < titles.len()),
                ListAction::Remove => {
                    titles.remove(index);
                    return (remove_empty_list(lists, rating), true);
                }
            };
            if let Some(other) = direction {
                titles.swap(index, other);
            }
            (true, direction.is_some())
        })
    }

    pub fn add(&self, rating: String, title: Title) -> io::Result<()> {
        self.edit(|lists| {
            if let Some(saved) = lists.values_mut().flatten().find(|saved| {
                saved.matches(title.id())
                    || title.tmdb_id.as_deref().is_some_and(|id| saved.matches(id))
            }) {
                let mut changed = false;
                if saved.tmdb_id.is_none() && title.tmdb_id.is_some() {
                    saved.tmdb_id = title.tmdb_id;
                    changed = true;
                }
                if saved.imdb_id.is_empty() && !title.imdb_id.is_empty() {
                    saved.imdb_id = title.imdb_id;
                    changed = true;
                }
                return ((), changed);
            }
            lists.entry(rating).or_default().push(title);
            ((), true)
        })
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.edit(|lists| {
            let Some(rating) = saved_rating(lists, id).map(str::to_owned) else {
                return ((), false);
            };
            let titles = lists
                .get_mut(&rating)
                .expect("rating was found in the lists");
            titles.retain(|title| !title.matches(id));
            remove_empty_list(lists, &rating);
            ((), true)
        })
    }

    fn edit<T>(&self, change: impl FnOnce(&mut Lists) -> (T, bool)) -> io::Result<T> {
        let mut current = self
            .0
            .lists
            .lock()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let mut updated = current.clone();
        let (result, changed) = change(&mut updated);
        if changed {
            let dir = self.0.path.parent().expect("lists.json has a parent");
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer_pretty(&mut file, &updated)?;
            file.write_all(b"\n")?;
            file.as_file().sync_all()?;
            file.persist(&self.0.path)?;
            *current = updated;
            // The rename already succeeded; keep memory consistent even if syncing the directory fails.
            #[cfg(unix)]
            File::open(dir)?.sync_all()?;
        }
        Ok(result)
    }
}

fn remove_empty_list(lists: &mut Lists, rating: &str) -> bool {
    if lists.get(rating).is_some_and(Vec::is_empty) {
        lists.remove(rating);
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_a_tmdb_match_to_an_existing_imdb_entry() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("lists.json"),
            r#"{"PG":[{"imdb_id":"tt1234567","title":"Example","year":"2020","poster":null}]}"#,
        )?;
        let store = Store::open(dir.path().into())?;
        store.add(
            "Unrated".into(),
            Title {
                imdb_id: "tt1234567".into(),
                tmdb_id: Some("movie-42".into()),
                title: "Example".into(),
                year: "2020".into(),
                poster: None,
            },
        )?;
        let reopened = Store::open(dir.path().into())?;
        reopened.read(|lists| {
            assert_eq!(lists.len(), 1);
            assert_eq!(lists["PG"].len(), 1);
            assert_eq!(saved_rating(lists, "tt1234567"), Some("PG"));
            assert_eq!(saved_rating(lists, "movie-42"), Some("PG"));
        })
    }

    #[test]
    fn persists_moves_and_removes_empty_lists() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().into())?;
        for id in ["tt0000001", "tt0000002"] {
            let title = Title {
                imdb_id: id.into(),
                tmdb_id: None,
                title: id.into(),
                year: "2000".into(),
                poster: None,
            };
            store.add("PG".into(), title.clone())?;
            store.add("G".into(), title)?;
        }
        assert_eq!(store.read(Lists::len)?, 1);
        store.edit_list("PG", "tt0000002", ListAction::Up)?;
        let reopened = Store::open(dir.path().into())?;
        assert_eq!(
            reopened.read(|lists| lists["PG"][0].imdb_id.clone())?,
            "tt0000002"
        );
        assert!(reopened.edit_list("PG", "tt0000001", ListAction::Remove)?);
        assert!(!reopened.edit_list("PG", "tt0000002", ListAction::Remove)?);
        assert!(Store::open(dir.path().into())?.read(Lists::is_empty)?);
        Ok(())
    }
}
