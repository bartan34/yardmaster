//! `spotlight_status`: which dev folders Spotlight indexes and which Yardmaster keeps
//! out, read-only. The server has no tool that changes the privacy list.

use std::path::Path;

use schemars::JsonSchema;
use serde::Serialize;
use yardmaster_core::SpotlightSettings;
use yardmaster_space::spotlight::{self, Api};

/// Result of `spotlight_status`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SpotlightOutput {
    /// Whether a report could be produced (macOS, a home folder, a data folder).
    pub available: bool,
    /// Why there is no report, or what to do about an unusable privacy list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The page: `api`, `enabled`, `rows` (path, label, group, status, indexed, chosen,
    /// pending, changes_24h), `others`, `lost`, `potential`, `checked_at_ms`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<serde_json::Value>,
}

fn unavailable(message: &str) -> SpotlightOutput {
    SpotlightOutput {
        available: false,
        message: Some(message.to_owned()),
        report: None,
    }
}

/// Measures the page, or says why it cannot.
#[must_use]
pub fn status(data_dir: Option<&Path>, settings: &SpotlightSettings) -> SpotlightOutput {
    if !cfg!(target_os = "macos") {
        return unavailable("Spotlight is macOS only.");
    }
    let Some(data_dir) = data_dir else {
        return unavailable("no Yardmaster data folder known");
    };
    let Some(report) = spotlight::measure(data_dir, settings) else {
        return unavailable("could not measure Spotlight (no home folder)");
    };
    let message = match &report.api {
        Api::Ready => None,
        Api::Unsupported => Some("Spotlight is macOS only.".to_owned()),
        Api::Unavailable(why) => Some(format!(
            "Spotlight's privacy list cannot be read here ({why}); counts may still be listed."
        )),
    };
    SpotlightOutput {
        available: true,
        message,
        report: serde_json::to_value(&report).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_data_folder_it_says_so() {
        let out = status(None, &SpotlightSettings::default());
        assert!(!out.available);
        assert!(out.message.is_some() && out.report.is_none());
    }
}
