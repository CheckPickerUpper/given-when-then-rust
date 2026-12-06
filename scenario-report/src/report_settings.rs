//! The settings a run's page is drawn with, kept in the report so a page drawn again from
//! `report.json` looks the same.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The page's title, and how long a case's latest attempt runs before the page marks it slow.
#[derive(Debug, Deserialize, Serialize)]
pub struct ReportSettings {
    pub title: String,
    pub slow_after: Duration,
}

impl ReportSettings {
    pub const DEFAULT_TITLE: &str = "Scenario report";
    pub const DEFAULT_SLOW_AFTER: Duration = Duration::from_secs(5);
}

impl Default for ReportSettings {
    fn default() -> Self {
        Self {
            title: Self::DEFAULT_TITLE.to_owned(),
            slow_after: Self::DEFAULT_SLOW_AFTER,
        }
    }
}
