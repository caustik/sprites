//! Search results keep their original collection and pack identities through sorting.

use crate::Pack;
use crate::collection::{Library, Pick};

pub(crate) struct Card {
    pub name: String,
    pub source: String,
    pub pick: Pick,
    pub pack: Pack,
}

pub(crate) struct Group {
    pub label: String,
    pub count: Option<usize>,
    pub missing: bool,
}

pub(crate) struct Catalog {
    pub groups: Vec<Group>,
    pub cards: Vec<Card>,
    pub issues: Vec<String>,
    pub scanning: usize,
}

impl Catalog {
    pub(crate) fn read(library: &Library, scope: Option<usize>, query: &str) -> Self {
        let query = query.to_lowercase();
        let mut groups = Vec::new();
        let mut cards = Vec::new();
        let mut issues = Vec::new();
        let mut scanning = 0;
        for (id, collection) in library.collections().iter().enumerate() {
            let label = library.label(collection.folder.as_deref());
            let selected = scope.is_none_or(|selected| id == selected);
            let listing = collection.index();
            if listing.is_none() {
                scanning += 1;
            }
            let index = listing.and_then(|result| result.as_ref().ok());
            if selected && let Some(index) = index {
                issues.extend(index.skipped.iter().map(|message| format!("{label}   /   {message}")));
                for (entry, item) in index.entries.iter().enumerate() {
                    let name = item.name.to_lowercase();
                    if query.split_whitespace().all(|word| name.contains(word)) {
                        let pick = Pick::Named { collection: id, entry };
                        cards.push(Card { name: item.name.clone(), source: label.clone(), pick, pack: item.pack.clone() });
                    }
                }
            }
            let missing = matches!(listing, Some(Err(_)));
            if missing && selected {
                issues.push(format!("{label}   /   Folder unavailable"));
            }
            groups.push(Group { label, count: index.map(|i| i.entries.len()), missing });
        }
        cards.sort_by_cached_key(|card| card.name.to_lowercase());
        Self { groups, cards, issues, scanning }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn searching_and_sorting_keep_duplicate_packs_in_their_own_collections() {
        let home = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        for place in ["East", "West"] {
            let dir = home.path().join(place).join("Woods");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("lights.png"), include_bytes!("../examples/lights.png")).unwrap();
            fs::write(dir.join("Broken.spr"), "{").unwrap();
            for name in ["Willow", "森", "Oak", "Maple"] {
                fs::write(dir.join(format!("{name}.spr")), include_bytes!("../examples/wisp.spr")).unwrap();
            }
            let id = library.add(dir).unwrap();
            library.collections()[id].wait_for_index();
        }
        let all = Catalog::read(&library, None, "");
        assert_eq!(all.issues.len(), 2);
        assert_eq!(all.cards.len(), library.collections()[0].wait_for_index().entries.len() + 8);
        assert_ne!(all.groups[1].label, all.groups[2].label);
        for card in &all.cards {
            let selected = library.select(card.pick).unwrap();
            match &card.pack {
                Pack::File(path) => assert_eq!(selected, Pack::Collected(path.clone(), card.source.clone())),
                other => assert_eq!(&selected, other),
            }
        }
        let found = Catalog::read(&library, Some(2), "  森 ");
        assert_eq!(found.cards.len(), 1);
        assert!(found.cards[0].source.contains("West"));
        assert_eq!(found.cards[0].name, "森");
        let east = Catalog::read(&library, Some(1), "will");
        assert_eq!(east.issues.len(), 1);
        assert_eq!(east.cards.len(), 1);
        assert!(east.cards[0].source.contains("East"));
        let empty = Catalog::read(&library, Some(1), "pip");
        assert!(empty.cards.is_empty());
        assert_eq!(Catalog::read(&library, None, " pIP ").cards.len(), 1);
    }

    #[test]
    fn local_browser_previews() {
        let Some(root) = crate::test_support::local_path("SPRITES_CORPUS") else { return };
        let mut library = Library::default();
        let id = library.add(root).unwrap();
        let count = library.collections()[id].wait_for_index().entries.len();
        let catalog = Catalog::read(&library, Some(id), "");
        let mut animated = 0;
        let mut largest = (0, 0);
        for card in &catalog.cards {
            let sprite = library.select(card.pick).unwrap().load().unwrap();
            let preview = sprite.preview();
            let start = preview.sample(Duration::ZERO);
            largest.0 = largest.0.max(start.image.width());
            largest.1 = largest.1.max(start.image.height());
            assert_eq!(start.image.dimensions(), sprite.dimensions());
            if let Some(delay) = start.remaining {
                assert!(delay > Duration::ZERO);
                assert_eq!(preview.sample(delay).image.dimensions(), sprite.dimensions());
                animated += 1;
            }
        }
        assert_eq!(catalog.cards.len(), count);
        println!("browser: {count} previews, {animated} animated, {} skipped, max dimensions {largest:?}", catalog.issues.len());
    }
}
