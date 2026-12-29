//! Repository statistics computed directly in-process via [`GixRepo`]
//! (zero `git.exe` subprocesses).

use std::collections::{BTreeMap, HashMap};

use chrono::{TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};

use crate::gix_repo::{GixRepo, RepoError};

/// Default maximum commits sampled for statistics computation.
pub const DEFAULT_STATS_MAX_COMMITS: usize = 5_000;

/// Commit count for one contributor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContributorStat {
    pub name: String,
    pub email: String,
    pub commits: usize,
}

/// Aggregated repository history statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStats {
    /// Number of commits inspected.
    pub total_commits_sampled: usize,
    /// Top contributors sorted descending by commit count.
    pub contributors: Vec<ContributorStat>,
    /// Chronological monthly buckets (`("YYYY-MM", count)`).
    pub commits_by_month: Vec<(String, usize)>,
    /// 24-element hourly distribution (`0..24`, UTC).
    pub commits_by_hour: [usize; 24],
}

/// Traverse up to `max_commits` from `HEAD` (falling back to all refs when
/// empty) and aggregate contributors, monthly trends, and hourly activity.
pub fn compute_repo_stats(gix: &GixRepo, max_commits: usize) -> Result<RepoStats, RepoError> {
    let authors = gix.sample_head_authors(max_commits)?;
    let sampled = authors.len();
    let mut contrib_map: HashMap<String, ContributorStat> = HashMap::new();
    let mut month_map: BTreeMap<String, usize> = BTreeMap::new();
    let mut hours = [0usize; 24];

    for (name, email, timestamp) in authors {
        let key = email.to_lowercase();
        let entry = contrib_map.entry(key).or_insert_with(|| ContributorStat {
            name,
            email,
            commits: 0,
        });
        entry.commits += 1;

        if let Some(dt) = Utc.timestamp_opt(timestamp, 0).single() {
            let ym = dt.format("%Y-%m").to_string();
            *month_map.entry(ym).or_insert(0) += 1;
            hours[dt.hour() as usize] += 1;
        }
    }

    let mut contributors: Vec<ContributorStat> = contrib_map.into_values().collect();
    contributors.sort_by(|a, b| b.commits.cmp(&a.commits).then_with(|| a.name.cmp(&b.name)));
    let commits_by_month: Vec<(String, usize)> = month_map.into_iter().collect();

    Ok(RepoStats {
        total_commits_sampled: sampled,
        contributors,
        commits_by_month,
        commits_by_hour: hours,
    })
}
