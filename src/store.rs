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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_rating: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_tv: bool,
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

    pub fn can_merge(&self) -> bool {
        !self.is_tv
            && !self
                .tmdb_id
                .as_deref()
                .is_some_and(|id| id.starts_with("tv-"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum ListEntry {
    Series {
        #[serde(default)]
        title: String,
        entries: Vec<Title>,
    },
    Item(Title),
}

impl ListEntry {
    pub fn series_title(&self) -> Option<&str> {
        match self {
            Self::Series { title, .. } => Some(title),
            Self::Item(_) => None,
        }
    }

    pub fn titles(&self) -> &[Title] {
        match self {
            Self::Series { entries, .. } => entries,
            Self::Item(title) => std::slice::from_ref(title),
        }
    }

    fn titles_mut(&mut self) -> &mut [Title] {
        match self {
            Self::Series { entries, .. } => entries,
            Self::Item(title) => std::slice::from_mut(title),
        }
    }
}

fn read_lists(file: File) -> io::Result<Lists> {
    let lists: BTreeMap<String, Vec<serde_json::Value>> =
        serde_json::from_reader(io::BufReader::new(file))?;
    lists
        .into_iter()
        .map(|(rating, values)| {
            let entries = values
                .into_iter()
                .map(|value| {
                    if value.get("type").is_some() {
                        serde_json::from_value(value)
                    } else {
                        serde_json::from_value(value).map(ListEntry::Item)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok((rating, entries))
        })
        .collect()
}

pub type Lists = BTreeMap<String, Vec<ListEntry>>;

pub fn saved_rating<'a>(lists: &'a Lists, id: &str) -> Option<&'a str> {
    lists.iter().find_map(|(rating, titles)| {
        titles
            .iter()
            .flat_map(ListEntry::titles)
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
            Ok(file) => read_lists(file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Lists::new(),
            Err(error) => return Err(error),
        };
        lists.retain(|_, entries| {
            entries.retain(|entry| !entry.titles().is_empty());
            for entry in entries.iter_mut() {
                if let ListEntry::Series { title, entries } = entry
                    && title.is_empty()
                {
                    *title = entries[0].title.clone();
                }
            }
            !entries.is_empty()
        });
        consolidate_series(&mut lists);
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
            let Some(entries) = lists.get_mut(rating) else {
                return (false, false);
            };
            let Some(index) = entries
                .iter()
                .position(|entry| entry.titles().iter().any(|title| title.matches(id)))
            else {
                return (true, false);
            };
            if let ListEntry::Series {
                entries: members, ..
            } = &mut entries[index]
            {
                let member = members
                    .iter()
                    .position(|title| title.matches(id))
                    .expect("member was found");
                let changed = edit_entries(members, member, action);
                if members.is_empty() {
                    entries.remove(index);
                }
                return (remove_empty_list(lists, rating), changed);
            }
            let changed = edit_entries(entries, index, action);
            (remove_empty_list(lists, rating), changed)
        })
    }

    pub fn add(&self, rating: String, title: Title) -> io::Result<()> {
        self.edit(|lists| {
            if let Some(saved) = lists
                .values_mut()
                .flatten()
                .flat_map(ListEntry::titles_mut)
                .find(|saved| {
                    saved.matches(title.id())
                        || title.tmdb_id.as_deref().is_some_and(|id| saved.matches(id))
                })
            {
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
            lists
                .entry(rating)
                .or_default()
                .push(ListEntry::Item(title));
            ((), true)
        })
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.edit(|lists| {
            let Some(rating) = saved_rating(lists, id).map(str::to_owned) else {
                return ((), false);
            };
            let entries = lists.get_mut(&rating).expect("rating was found");
            entries.retain_mut(|entry| match entry {
                ListEntry::Item(item) => !item.matches(id),
                ListEntry::Series { entries, .. } => {
                    entries.retain(|item| !item.matches(id));
                    !entries.is_empty()
                }
            });
            remove_empty_list(lists, &rating);
            ((), true)
        })
    }

    pub fn move_series(&self, rating: &str, title: &str, action: ListAction) -> io::Result<bool> {
        self.edit(|lists| {
            let Some(entries) = lists.get_mut(rating) else {
                return (false, false);
            };
            if matches!(action, ListAction::Remove) {
                return (true, false);
            }
            let changed = entries
                .iter()
                .position(|entry| entry.series_title() == Some(title))
                .is_some_and(|index| edit_entries(entries, index, action));
            (remove_empty_list(lists, rating), changed)
        })
    }

    pub fn unlink(&self, rating: &str, id: &str) -> io::Result<Option<String>> {
        self.edit(|lists| {
            let Some(entries) = lists.get_mut(rating) else {
                return (None, false);
            };
            let Some(index) = entries.iter().position(|entry| {
                entry.series_title().is_some()
                    && entry.titles().iter().any(|title| title.matches(id))
            }) else {
                return (None, false);
            };
            let ListEntry::Series {
                entries: members, ..
            } = &mut entries[index]
            else {
                unreachable!()
            };
            let member = members
                .iter()
                .position(|title| title.matches(id))
                .expect("member was found");
            let mut item = members.remove(member);
            let destination = item
                .original_rating
                .take()
                .unwrap_or_else(|| rating.to_owned());
            let series_empty = members.is_empty();
            if series_empty {
                entries.remove(index);
            }
            if destination == rating {
                entries.insert(index + usize::from(!series_empty), ListEntry::Item(item));
            } else {
                lists
                    .entry(destination.clone())
                    .or_default()
                    .push(ListEntry::Item(item));
            }
            (Some(destination), true)
        })
    }

    pub fn merge(
        &self,
        rating: &str,
        id: &str,
        title: &str,
        create: bool,
    ) -> io::Result<Option<String>> {
        self.edit(|lists| {
            let series = lists
                .values()
                .flatten()
                .filter_map(ListEntry::series_title)
                .find(|name| name.to_lowercase() == title.to_lowercase());
            let name = match (series, create) {
                (Some(name), _) => name.to_owned(),
                (None, true) => title.to_owned(),
                (None, false) => return (None, false),
            };
            let Some(entries) = lists.get_mut(rating) else {
                return (None, false);
            };
            let Some(source) = entries.iter().position(|entry| {
                entry
                    .titles()
                    .iter()
                    .any(|item| item.matches(id) && item.can_merge())
            }) else {
                return (None, false);
            };
            if entries[source].series_title() == Some(&name) {
                return (Some(rating.to_owned()), false);
            }
            let mut item = match &mut entries[source] {
                ListEntry::Item(item) => item.clone(),
                ListEntry::Series {
                    entries: members, ..
                } => {
                    let index = members
                        .iter()
                        .position(|item| item.matches(id))
                        .expect("member was found");
                    members.remove(index)
                }
            };
            if matches!(entries[source], ListEntry::Item(_)) || entries[source].titles().is_empty()
            {
                entries.remove(source);
            }
            item.original_rating
                .get_or_insert_with(|| rating.to_owned());
            if let Some(ListEntry::Series {
                entries: members, ..
            }) = lists
                .values_mut()
                .flatten()
                .find(|entry| entry.series_title() == Some(&name))
            {
                members.push(item);
            } else {
                lists
                    .get_mut(rating)
                    .expect("source rating was found")
                    .insert(
                        source,
                        ListEntry::Series {
                            title: name,
                            entries: vec![item],
                        },
                    );
            }
            consolidate_series(lists);
            (saved_rating(lists, id).map(str::to_owned), true)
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
            consolidate_series(&mut updated);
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

pub fn maturity(rating: &str) -> u8 {
    match rating.trim().to_ascii_uppercase().as_str() {
        "G" | "TV-Y" => 0,
        "TV-Y7" | "TV-Y7-FV" | "TV-G" => 1,
        "PG" | "TV-PG" | "M" | "GP" => 2,
        "PG-13" | "TV-14" => 3,
        "R" => 4,
        "NC-17" | "TV-MA" | "X" => 5,
        _ => 6,
    }
}

fn consolidate_series(lists: &mut Lists) {
    let mut destinations = BTreeMap::<String, &str>::new();
    for (rating, entries) in lists.iter() {
        for entry in entries {
            let Some(title) = entry.series_title() else {
                continue;
            };
            for movie in entry.titles() {
                let original = movie.original_rating.as_deref().unwrap_or(rating);
                let destination = destinations.entry(title.to_lowercase()).or_insert(original);
                if (maturity(original), original) > (maturity(destination), *destination) {
                    *destination = original;
                }
            }
        }
    }
    let destinations: BTreeMap<_, _> = destinations
        .into_iter()
        .map(|(title, rating)| (title, rating.to_owned()))
        .collect();

    let mut moving = Vec::new();
    for (rating, entries) in lists.iter_mut() {
        let mut kept = Vec::with_capacity(entries.len());
        for mut entry in entries.drain(..) {
            if let ListEntry::Series {
                title,
                entries: members,
            } = &mut entry
            {
                for movie in members {
                    movie.original_rating.get_or_insert_with(|| rating.clone());
                }
                let destination = &destinations[&title.to_lowercase()];
                if destination != rating
                    || kept.iter().any(|entry: &ListEntry| {
                        entry
                            .series_title()
                            .is_some_and(|name| name.to_lowercase() == title.to_lowercase())
                    })
                {
                    moving.push((destination.clone(), entry));
                    continue;
                }
            }
            kept.push(entry);
        }
        *entries = kept;
    }
    for (rating, entry) in moving {
        let ListEntry::Series {
            title,
            entries: members,
        } = entry
        else {
            unreachable!()
        };
        let entries = lists.entry(rating).or_default();
        if let Some(ListEntry::Series {
            entries: existing, ..
        }) = entries.iter_mut().find(|entry| {
            entry
                .series_title()
                .is_some_and(|name| name.to_lowercase() == title.to_lowercase())
        }) {
            existing.extend(members);
        } else {
            entries.push(ListEntry::Series {
                title,
                entries: members,
            });
        }
    }
    lists.retain(|_, entries| !entries.is_empty());
}

fn edit_entries<T>(entries: &mut Vec<T>, index: usize, action: ListAction) -> bool {
    let other = match action {
        ListAction::Up => index.checked_sub(1),
        ListAction::Down => Some(index + 1).filter(|next| *next < entries.len()),
        ListAction::Remove => {
            entries.remove(index);
            return true;
        }
    };
    if let Some(other) = other {
        entries.swap(index, other);
    }
    other.is_some()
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
    fn unlink_restores_ratings_and_preserves_series_order() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("lists.json"),
            r#"{"PG-13":[
                {"type":"Item","imdb_id":"tt0000000","title":"Before","year":"2000"},
                {"type":"Series","title":"Series","entries":[
                    {"imdb_id":"tt0000001","title":"First","year":"2001","original_rating":"PG"},
                    {"imdb_id":"tt0000002","title":"Second","year":"2002","original_rating":"PG-13"},
                    {"imdb_id":"tt0000003","title":"Third","year":"2003","original_rating":"PG"}]},
                {"type":"Item","imdb_id":"tt0000004","title":"After","year":"2004"}
            ],"PG":[{"type":"Item","imdb_id":"tt0000005","title":"Existing","year":"2005"}]}"#,
        )?;
        let store = Store::open(dir.path().into())?;
        assert_eq!(
            store.unlink("PG-13", "tt0000002")?.as_deref(),
            Some("PG-13")
        );
        store.read(|lists| {
            assert_eq!(
                lists["PG-13"]
                    .iter()
                    .map(|entry| entry.titles()[0].id())
                    .collect::<Vec<_>>(),
                ["tt0000000", "tt0000002", "tt0000004"]
            );
            assert_eq!(
                lists["PG"]
                    .iter()
                    .map(|entry| entry.titles()[0].id())
                    .collect::<Vec<_>>(),
                ["tt0000005", "tt0000001"]
            );
            assert_eq!(
                lists["PG"][1]
                    .titles()
                    .iter()
                    .map(Title::id)
                    .collect::<Vec<_>>(),
                ["tt0000001", "tt0000003"]
            );
        })?;
        assert_eq!(store.unlink("PG", "tt0000001")?.as_deref(), Some("PG"));
        store.read(|lists| {
            assert_eq!(lists["PG"][1].series_title(), Some("Series"));
            assert_eq!(lists["PG"][1].titles()[0].id(), "tt0000003");
            assert_eq!(lists["PG"][2].titles()[0].id(), "tt0000001");
        })?;
        assert_eq!(store.unlink("PG", "tt0000003")?.as_deref(), Some("PG"));
        assert_eq!(store.unlink("PG", "tt0000003")?, None);
        let reopened = Store::open(dir.path().into())?;
        reopened.read(|lists| {
            assert!(
                lists["PG"]
                    .iter()
                    .all(|entry| entry.series_title().is_none())
            );
            assert_eq!(
                lists["PG"]
                    .iter()
                    .map(|entry| entry.titles()[0].id())
                    .collect::<Vec<_>>(),
                ["tt0000005", "tt0000003", "tt0000001"]
            );
        })
    }

    #[test]
    fn unlink_to_another_list_and_missing_entries() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("lists.json"),
            r#"{"PG-13":[{"type":"Series","title":"Series","entries":[{"imdb_id":"tt0000001","title":"First","year":"2001","original_rating":"PG"},{"imdb_id":"tt0000002","title":"Second","year":"2002","original_rating":"PG-13"}]}]}"#,
        )?;
        let store = Store::open(dir.path().into())?;
        assert_eq!(store.unlink("G", "tt0000001")?, None);
        assert_eq!(store.unlink("PG-13", "tt0000001")?.as_deref(), Some("PG"));
        store.read(|lists| {
            assert_eq!(lists["PG"][0].titles()[0].id(), "tt0000001");
            assert_eq!(lists["PG-13"][0].titles()[0].id(), "tt0000002");
        })
    }

    #[test]
    fn relink_moves_a_member_and_recalculates_both_series() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("lists.json"),
            r#"{"PG-13":[{"type":"Series","title":"Source","entries":[
                {"imdb_id":"tt0000001","title":"First","year":"2001","original_rating":"PG"},
                {"imdb_id":"tt0000002","title":"Second","year":"2002","original_rating":"PG-13"}]}],
                "G":[{"type":"Series","title":"Destination","entries":[
                {"imdb_id":"tt0000003","title":"Third","year":"2003","original_rating":"G"}]}]}"#,
        )?;
        let store = Store::open(dir.path().into())?;
        assert_eq!(
            store
                .merge("PG-13", "tt0000002", "Destination", false)?
                .as_deref(),
            Some("PG-13")
        );
        let reopened = Store::open(dir.path().into())?;
        reopened.read(|lists| {
            assert_eq!(lists["PG"][0].series_title(), Some("Source"));
            assert_eq!(lists["PG"][0].titles()[0].id(), "tt0000001");
            assert_eq!(lists["PG-13"][0].series_title(), Some("Destination"));
            assert_eq!(
                lists["PG-13"][0]
                    .titles()
                    .iter()
                    .map(Title::id)
                    .collect::<Vec<_>>(),
                ["tt0000003", "tt0000002"]
            );
            assert!(!lists.contains_key("G"));
        })
    }

    #[test]
    fn groups_series_under_the_most_mature_remaining_rating() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("lists.json"),
            r#"{
            "PG": [
                {"type":"Series","title":"Example Series","entries":[{"imdb_id":"tt1234567","title":"First","year":"2020"}]},
                {"type":"Item","imdb_id":"tt1234568","title":"Second","year":"2021"}
            ],
            "PG-13": [
                {"imdb_id":"tt1234569","title":"Third","year":"2022"},
                {"type":"Series","title":"example series","entries":[{"imdb_id":"tt1234570","title":"Fourth","year":"2023"}]}
            ]
        }"#,
        )?;
        let store = Store::open(dir.path().into())?;
        assert_eq!(
            store
                .read(|lists| saved_rating(lists, "tt1234567").map(str::to_owned))?
                .as_deref(),
            Some("PG-13")
        );
        assert_eq!(
            store
                .merge("PG", "tt1234568", "Example Series", false)?
                .as_deref(),
            Some("PG-13")
        );
        assert_eq!(
            store
                .merge("PG-13", "tt1234569", "example series", false)?
                .as_deref(),
            Some("PG-13")
        );
        store.edit_list("PG-13", "tt1234568", ListAction::Up)?;
        let reopened = Store::open(dir.path().into())?;
        reopened.read(|lists| {
            assert!(!lists.contains_key("PG"));
            assert_eq!(lists["PG-13"].len(), 1);
            assert_eq!(lists["PG-13"][0].titles()[1].title, "Second");
            assert_eq!(lists["PG-13"][0].series_title(), Some("example series"));
            assert_eq!(saved_rating(lists, "tt1234569"), Some("PG-13"));
            assert_eq!(saved_rating(lists, "tt1234567"), Some("PG-13"));
        })?;
        reopened.remove("tt1234569")?;
        reopened.remove("tt1234570")?;
        assert!(reopened.read(|lists| !lists.contains_key("PG-13"))?);
        assert_eq!(reopened.read(|lists| lists["PG"][0].titles().len())?, 2);
        Ok(())
    }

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
                original_rating: None,
                is_tv: false,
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
                original_rating: None,
                is_tv: false,
            };
            store.add("PG".into(), title.clone())?;
            store.add("G".into(), title)?;
        }
        assert_eq!(store.read(Lists::len)?, 1);
        store.edit_list("PG", "tt0000002", ListAction::Up)?;
        let reopened = Store::open(dir.path().into())?;
        assert_eq!(
            reopened.read(|lists| lists["PG"][0].titles()[0].imdb_id.clone())?,
            "tt0000002"
        );
        assert!(reopened.edit_list("PG", "tt0000001", ListAction::Remove)?);
        assert!(!reopened.edit_list("PG", "tt0000002", ListAction::Remove)?);
        assert!(Store::open(dir.path().into())?.read(Lists::is_empty)?);
        Ok(())
    }
}
