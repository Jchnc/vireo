//! Searching and filtering the listings of the registries.

use crate::index::Listing;

/// What a word counts for where it is found.
const NAME_IS: u32 = 100;
const NAME_STARTS: u32 = 60;
const NAME_WORD_STARTS: u32 = 50;
const NAME_HAS: u32 = 35;
const ID_HAS: u32 = 30;
const TAG_IS: u32 = 30;
const CATEGORY_IS: u32 = 25;
const TAG_HAS: u32 = 15;
const PUBLISHER_HAS: u32 = 10;
const DESCRIPTION_HAS: u32 = 10;

/// How well `listing` answers `query`, or `None` when some word of it is
/// found nowhere. A name counts most, then the id, tags and categories,
/// then the publisher and the description.
pub fn score(listing: &Listing, query: &str) -> Option<u32> {
    let name = listing.name.to_lowercase();
    let id = listing.id.to_lowercase();
    let publisher = listing.publisher.name.to_lowercase();
    let description = listing.description.to_lowercase();
    let tags: Vec<String> = listing.tags.iter().map(|tag| tag.to_lowercase()).collect();
    let categories: Vec<String> = listing
        .categories
        .iter()
        .map(|category| category.to_lowercase())
        .collect();
    let mut total = 0;
    for word in query.to_lowercase().split_whitespace() {
        let mut best = 0;
        let mut found = |points: u32, hit: bool| {
            if hit {
                best = best.max(points);
            }
        };
        found(NAME_IS, name == word);
        found(NAME_STARTS, name.starts_with(word));
        found(
            NAME_WORD_STARTS,
            name.split(|c: char| !c.is_alphanumeric())
                .any(|part| part.starts_with(word)),
        );
        found(NAME_HAS, name.contains(word));
        found(ID_HAS, id.contains(word));
        found(TAG_IS, tags.iter().any(|tag| tag == word));
        found(
            CATEGORY_IS,
            categories.iter().any(|category| category == word),
        );
        found(TAG_HAS, tags.iter().any(|tag| tag.contains(word)));
        found(PUBLISHER_HAS, publisher.contains(word));
        found(DESCRIPTION_HAS, description.contains(word));
        if best == 0 {
            return None;
        }
        total += best;
    }
    Some(total)
}

/// The indexes of `items` that answer `query` and are filed under
/// `category`, best first. Without a query the featured come first and the
/// rest follow by name.
pub fn rank<T>(
    items: &[T],
    listing: impl Fn(&T) -> &Listing,
    query: &str,
    category: Option<&str>,
) -> Vec<usize> {
    let query = query.trim();
    let mut hits: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            category.is_none_or(|wanted| {
                listing(item)
                    .categories
                    .iter()
                    .any(|category| category.eq_ignore_ascii_case(wanted))
            })
        })
        .filter_map(|(at, item)| {
            let found = listing(item);
            if query.is_empty() {
                Some((at, u32::from(found.featured)))
            } else {
                score(found, query).map(|points| (at, points))
            }
        })
        .collect();
    hits.sort_by(|a, b| {
        b.1.cmp(&a.1).then_with(|| {
            listing(&items[a.0])
                .name
                .to_lowercase()
                .cmp(&listing(&items[b.0]).name.to_lowercase())
        })
    });
    hits.into_iter().map(|(at, _)| at).collect()
}

/// The categories the listings are filed under, with how many each has:
/// the largest first.
pub fn categories<'a>(listings: impl IntoIterator<Item = &'a Listing>) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for listing in listings {
        for category in &listing.categories {
            match counts
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case(category))
            {
                Some((_, count)) => *count += 1,
                None => counts.push((category.clone(), 1)),
            }
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::listing;

    fn named(id: &str, name: &str, description: &str, tags: &[&str], category: &str) -> Listing {
        let mut entry = listing(id, &["1.0.0"]);
        entry.name = name.to_owned();
        entry.description = description.to_owned();
        entry.tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
        entry.categories = vec![category.to_owned()];
        entry
    }

    fn names(listings: &[Listing], query: &str, category: Option<&str>) -> Vec<String> {
        rank(listings, |entry| entry, query, category)
            .into_iter()
            .map(|at| listings[at].name.clone())
            .collect()
    }

    fn catalog() -> Vec<Listing> {
        vec![
            named(
                "acme.word-count",
                "Word Count",
                "Counts the words in a file.",
                &["text"],
                "Tools",
            ),
            named(
                "acme.dusk",
                "Dusk",
                "A dark theme with a warm tint.",
                &["dark"],
                "Themes",
            ),
            named(
                "acme.board",
                "Task Board",
                "Cards you drag between columns, a word-free tool.",
                &["kanban"],
                "Tools",
            ),
            named(
                "acme.env",
                "Env Guard",
                "Checks .env files.",
                &["dotenv"],
                "Languages",
            ),
        ]
    }

    #[test]
    fn a_name_beats_a_description() {
        let found = names(&catalog(), "word", None);
        assert_eq!(found, ["Word Count", "Task Board"]);
    }

    #[test]
    fn every_word_has_to_be_found_somewhere() {
        let listings = catalog();
        assert_eq!(names(&listings, "count text", None), ["Word Count"]);
        assert_eq!(names(&listings, "count kanban", None), [] as [&str; 0]);
        assert_eq!(names(&listings, "DARK theme", None), ["Dusk"]);
    }

    #[test]
    fn tags_and_ids_are_searched_too() {
        let listings = catalog();
        assert_eq!(names(&listings, "dotenv", None), ["Env Guard"]);
        assert_eq!(names(&listings, "acme.dusk", None), ["Dusk"]);
    }

    #[test]
    fn an_empty_query_lists_the_featured_first_then_by_name() {
        let mut listings = catalog();
        listings[3].featured = true;
        assert_eq!(
            names(&listings, "  ", None),
            ["Env Guard", "Dusk", "Task Board", "Word Count"]
        );
    }

    #[test]
    fn a_category_narrows_the_list() {
        let listings = catalog();
        assert_eq!(
            names(&listings, "", Some("tools")),
            ["Task Board", "Word Count"]
        );
        assert_eq!(names(&listings, "dark", Some("Tools")), [] as [&str; 0]);
    }

    #[test]
    fn categories_are_counted_largest_first() {
        let listings = catalog();
        assert_eq!(
            categories(&listings),
            [
                ("Tools".to_owned(), 2),
                ("Languages".to_owned(), 1),
                ("Themes".to_owned(), 1)
            ]
        );
    }
}
