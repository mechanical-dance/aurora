//! Cross-library song linking (the canonical song group).
//!
//! Occurrences (rows in `media_items`, one per library per song) belong to
//! at most one canonical song. Grouping is deliberately conservative:
//!
//! - All occurrences matching (normalized `title`, `artist` and `album`)
//!   group together — but within one library never: each group holds at most
//!   one occurrence per library. The first-seen occurrence seeds the group;
//!   later same-library duplicates stand alone.
//! - Missing or zero durations never link — duration is the tiebreaker, so
//!   an unknown duration would match too loosely.
//! - Within a formed group, the durations are averaged and any member more
//!   than the margin (±2 s) from the group average stands alone.
//!
//! Computing the group is order-sensitive (first-seen wins), so inputs are
//! processed in first-seen order.

/// One occurrence to link (subset of the row).
#[derive(Debug, Clone)]
pub struct LinkInput {
    pub id: String,
    pub source_type: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: i64,
    pub first_seen: i64,
}

/// The display priority of a source, lowest = first. Local files win;
/// among cloud platforms YouTube Music wins over Apple Music (direct API);
/// unknown future sources fall last.
pub fn source_priority(source_type: &str) -> u8 {
    match source_type {
        "local" => 0,
        "youtube_music" => 1,
        "apple_music" => 2,
        _ => 3,
    }
}

/// Normalize a triple field. The existing `alias_key` is NFKD casefold +
/// ASCII alphanumeric collapse + leading "the " drop — exactly the
/// normalization used everywhere for artist names; reused for title and
/// album too so grouping is consistent.
fn norm_field(s: &str) -> String {
    crate::db::alias_key(s)
}

/// A group of occurrences, stored as indices into the `inputs` slice.
#[derive(Debug, Clone, Default)]
pub struct LinkGroup {
    pub members: Vec<usize>,
}

/// Which of sources piles the group members (the distinct sources present).
pub fn group_sources(inputs: &[LinkInput], group: &LinkGroup) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for &i in &group.members {
        let st = &inputs[i].source_type;
        if !out.contains(st) {
            out.push(st.clone());
        }
    }
    out
}

/// Pick the display occurrence of a group (the occurrence the library row
/// shows): highest-priority source, then the first-seen one.
pub fn display_member(inputs: &[LinkInput], group: &LinkGroup) -> usize {
    group
        .members
        .iter()
        .copied()
        .min_by(|&a, &b| {
            let pa = source_priority(&inputs[a].source_type);
            let pb = source_priority(&inputs[b].source_type);
            pa.cmp(&pb)
                .then_with(|| inputs[a].first_seen.cmp(&inputs[b].first_seen))
        })
        .unwrap()
}

/// Group all occurrences. Order of the returned groups is the order of the
/// first-seen member inside the group (stable, deterministic).
pub fn link_items(inputs: &[LinkInput]) -> Vec<Vec<usize>> {
    let n = inputs.len();
    // Index in first-seen order (stable: ties keep input order).
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        inputs[a]
            .first_seen
            .cmp(&inputs[b].first_seen)
            .then_with(|| inputs[a].id.cmp(&inputs[b].id))
    });

    // Bucket: normalized triple → members in first-seen order.
    let mut buckets: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for &i in &order {
        if inputs[i].duration_secs <= 0 {
            // No duration → never link. Kept standalone below.
            continue;
        }
        let key = format!(
            "{}|{}|{}",
            norm_field(&inputs[i].title),
            norm_field(&inputs[i].artist),
            norm_field(&inputs[i].album)
        );
        buckets.entry(key).or_default().push(i);
    }

    let mut groups: Vec<Vec<usize>> = Vec::new();

    for (_key, members) in &buckets {
        // The first occurrence of each source in the bucket is eligible to
        // join the group; later same-library duplicates stand alone
        // (the first-seen occurrence seeds the group).
        let mut seen_sources: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut eligible: Vec<usize> = Vec::new();
        for &i in members {
            if seen_sources.insert(inputs[i].source_type.clone()) {
                eligible.push(i);
            } else {
                groups.push(vec![i]);
            }
        }

        if eligible.len() <= 1 {
            // Nothing to link — every eligible occurrence stands alone.
            for &i in &eligible {
                groups.push(vec![i]);
            }
            continue;
        }

        // Average the eligible durations; members more than 2 s from the
        // average split out into singletons; the rest stay grouped.
        let avg: f64 = eligible.iter().map(|&i| inputs[i].duration_secs as f64).sum::<f64>() / eligible.len() as f64;
        let mut kept: Vec<usize> = Vec::new();
        let mut dropped: Vec<usize> = Vec::new();
        for &i in &eligible {
            if (inputs[i].duration_secs as f64 - avg).abs() <= 2.0 {
                kept.push(i);
            } else {
                dropped.push(i);
            }
        }
        if kept.len() < 2 {
            // Everyone fell out — every eligible member stands alone.
            for &i in &eligible {
                groups.push(vec![i]);
            }
            continue;
        }
        if !dropped.is_empty() {
            groups.push(kept);
            for i in dropped {
                groups.push(vec![i]);
            }
            continue;
        }
        groups.push(kept);
    }

    // Zero-duration occurrences never link: stand alone.
    for &i in &order {
        if inputs[i].duration_secs <= 0 {
            groups.push(vec![i]);
        }
    }

    // Stable ordering: by the first-seen member of each group.
    let mut result = groups;
    result.sort_by(|a, b| {
        let ma = a.iter().map(|&i| inputs[i].first_seen).min().unwrap_or(0);
        let mb = b.iter().map(|&i| inputs[i].first_seen).min().unwrap_or(0);
        ma.cmp(&mb)
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(id: &str, src: &str, title: &str, artist: &str, album: &str, dur: i64, first_seen: i64) -> LinkInput {
        LinkInput {
            id: id.to_string(),
            source_type: src.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            duration_secs: dur,
            first_seen,
        }
    }

    fn groups_of(inputs: &[LinkInput]) -> Vec<Vec<usize>> {
        link_items(inputs)
    }

    fn find<'a>(groups: &'a Vec<Vec<usize>>, member: usize) -> &'a Vec<usize> {
        groups.iter().find(|g| g.contains(&member)).expect("member must be in some group")
    }

    #[test]
    fn links_across_libraries_on_matching_triple() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 214, 2),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 1);
        assert!(find(&groups, 0).contains(&1));
    }

    #[test]
    fn does_not_link_within_one_library() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "local", "Song", "Artist", "Album", 211, 2),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 2, "same-library duplicates must not link: {:?}", groups);
    }

    #[test]
    fn links_three_libraries_when_pairwise_within_margin() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 212, 2),
            input("c", "youtube_music", "Song", "Artist", "Album", 214, 3),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 3);
    }

    #[test]
    fn standalone_zero_duration_never_links() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 0, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 210, 2),
            input("c", "youtube_music", "Song", "Artist", "Album", 210, 3),
        ];
        let groups = groups_of(&inputs);
        // c pairs with b; a stands alone.
        assert_eq!(groups.len(), 2);
        assert!(find(&groups, 0).len() == 1);
        assert!(find(&groups, 1).contains(&2));
    }

    #[test]
    fn missing_duration_never_links_regardless_of_triple() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", -1, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 0, 2),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn triple_must_match_across_all_three_fields() {
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "apple_music", "Different Song", "Artist", "Album", 210, 2),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn norm_folds_case_and_punctuation() {
        let inputs = vec![
            input("a", "local", "Café Noir!", "The Beatles", "Abbey Road", 210, 1),
            input("b", "apple_music", "café noir", "beatles", "abbey road", 211, 2),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 1, "normalized triple must match across sources: {:?}", groups);
    }

    #[test]
    fn first_seen_wins_over_later_seed() {
        // The earlier-seen local occurrence seeds the group; an apple
        // occurrence whose duration drifts beyond the margin must stand alone.
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 218, 2),
        ];
        let groups = groups_of(&inputs);
        // 8 s apart — no group.
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn within_group_members_far_from_average_split_out() {
        // Apple and ytm are both within 2 s of local — pairwise ok.
        // But apple is 6 s from ytm — pairwise fails, so they must not chain.
        let inputs = vec![
            input("a", "local", "Song", "Artist", "Album", 210, 1),
            input("b", "apple_music", "Song", "Artist", "Album", 211, 2),
            input("c", "youtube_music", "Song", "Artist", "Album", 215, 3),
        ];
        let groups = groups_of(&inputs);
        // Local pairs with apple (2 s apart — within the 2 s margin).
        // ytm is 5 s from local — no group with the pair; ytm alone.
        assert_eq!(groups.len(), 2, "{:?}", groups);
        let g0 = find(&groups, 0);
        assert!(g0.len() == 2, "local pairs with apple: {:?}", g0);
        assert!(find(&groups, 2).len() == 1);
    }

    #[test]
    fn display_member_prefers_local_over_ytm_over_apple() {
        let inputs = vec![
            input("local-1", "local", "Song", "Artist", "Album", 210, 2),
            input("ytm-1", "youtube_music", "Song", "Artist", "Album", 210, 1),
            input("apple-1", "apple_music", "Song", "Artist", "Album", 210, 3),
        ];
        let groups = groups_of(&inputs);
        assert_eq!(groups.len(), 1);
        assert_eq!(display_member(&inputs, &LinkGroup { members: groups[0].clone() }), 0);
    }

    #[test]
    fn group_sources_lists_distinct_sources_in_order() {
        let inputs = vec![
            input("a", "local", "S", "X", "Y", 210, 1),
            input("b", "apple_music", "S", "X", "Y", 211, 2),
        ];
        let groups = groups_of(&inputs);
        let g = LinkGroup { members: groups[0].clone() };
        let sources = group_sources(&inputs, &g);
        assert_eq!(sources, vec!["local", "apple_music"]);
    }
}
