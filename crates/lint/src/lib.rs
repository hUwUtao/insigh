//! Pure-Rust mastering checkup linter, section segmenter, story generator,
//! and JSON exporter for Insigh.
//!
//! Runs off the audio thread (on the analysis worker or in `insigh-harness`).
//! Zero external dependencies beyond `insigh-dsp`.

#![warn(missing_docs)]

pub mod json;
pub mod profile;
pub mod rules;
pub mod sections;
pub mod story;
pub mod store;

pub use json::{cache_reports_dir, export_to_cache, to_json};
pub use profile::{DeliveryProfile, LintProfile, ReferenceProfile};
pub use rules::{CheckStatus, Finding, RuleCategory, RuleId, RuleScore, Severity};
pub use sections::{EnergyTier, EventKind, Section, TimelineEvent};
pub use store::{LintReport, MAX_SLOTS, MAX_WAVES, StoryStore, TakeSummary};
pub use story::{StoryLine, fmt_time};

/// Stateless orchestrator that updates [`StoryStore::report`] from its current slots.
pub struct LintEngine;

impl LintEngine {
    /// Recompute summary, sections, 20 lint rules, and story narrative in-place.
    pub fn evaluate(store: &mut StoryStore) {
        let slice: Vec<insigh_dsp::Slot> = store.slots.iter().copied().collect();
        let summary = rules::compute_summary(
            &slice,
            store.profile,
            store.sample_rate,
            store.channels,
            store.skipped_silent_slots(),
        );
        let (sections, events) = sections::analyze_structure(&slice, summary.integrated_lufs);
        let (scorecard, findings) =
            rules::run_all_rules(&summary, &slice, &sections, store.profile);
        let story_lines =
            story::generate_story(&summary, &sections, &events, &findings, store.profile);

        store.report = LintReport {
            profile: store.profile,
            summary,
            scorecard,
            findings,
            sections,
            events,
            story: story_lines,
        };
        store.version = store.version.wrapping_add(1);
    }
}
