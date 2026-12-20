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
    pub title: String,
    pub year: String,
    pub poster: Option<String>,
}

pub type Lists = BTreeMap<String, Vec<Title>>;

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

    pub fn edit_list(&self, rating: &str, imdb_id: &str, action: ListAction) -> io::Result<bool> {
        self.edit(|lists| {
            let Some(titles) = lists.get_mut(rating) else {
                return (false, false);
            };
            let Some(index) = titles.iter().position(|title| title.imdb_id == imdb_id) else {
                return (true, false);
            };
            let direction = match action {
                ListAction::Up => index.checked_sub(1),
                ListAction::Down => Some(index + 1).filter(|next| *next < titles.len()),
                ListAction::Remove => {
                    titles.remove(index);
                    if titles.is_empty() {
                        lists.remove(rating);
                        return (false, true);
                    }
                    return (true, true);
                }
            };
            if let Some(other) = direction {
                titles.swap(index, other);
            }
            (true, direction.is_some())
        })
    }

    pub fn edit<T>(&self, change: impl FnOnce(&mut Lists) -> (T, bool)) -> io::Result<T> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_moves_and_removes_empty_lists() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().into())?;
        store.edit(|lists| {
            lists.insert(
                "PG".into(),
                ["tt0000001", "tt0000002"]
                    .into_iter()
                    .map(|id| Title {
                        imdb_id: id.into(),
                        title: id.into(),
                        year: "2000".into(),
                        poster: None,
                    })
                    .collect(),
            );
            ((), true)
        })?;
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
