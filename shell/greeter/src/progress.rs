//! The startup progress of a launch, in words.
//!
//! The stages, their order, their weights, which of them count and the label of each while it is pending come from
//! `bsm-proto`, the one place that names them; the fraction is `bsm-proto`'s too. What the proto crate does not hold is how a
//! failure at each stage reads: those titles are here, and `tests/bsm-greeter-progress.test.py` keeps this file to that (one
//! distinct title for each stage, no copy of the table, no clock).

use bingux_ui::desktop::ProgressView;
use bsm_proto::progress::{ProgressModel, Stage};

/// What a failure at `stage` says.
pub fn failure_title(stage: Stage) -> &'static str {
    match stage {
        Stage::AuthAccepted => "The sign-in was not accepted",
        Stage::PamSession => "Your session could not be opened",
        Stage::HostConnected => "The desktop could not be started",
        Stage::GnoblinReady => "The desktop did not start in time",
        Stage::OutputsConfigured => "The displays could not be prepared",
        Stage::BinguxLaunched => "Bingux could not be started",
        Stage::SurfacesMapped => "The desktop surfaces did not appear",
        Stage::DesktopReady => "The desktop did not draw its first frame",
        Stage::ReadyToReveal => "The desktop could not be shown",
    }
}

/// "done of total" while the first stage not yet reached is the counted one and reports its counts.
pub fn counts(model: &ProgressModel) -> String {
    match (model.pending(), model.counted_stage) {
        (Some(pending), Some(counted))
            if model.failure.is_none() && pending == counted && model.total > 0 =>
        {
            format!("{} of {}", model.done, model.total)
        }
        _ => String::new(),
    }
}

/// The lower-case words of `text`, with punctuation taken out.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character.is_whitespace() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// The backend's message says the same as the failure title when most of its words are already in it ("did not draw its first
/// frame" and "... in time"): then it is not shown a second time.
pub fn repeats_title(title: &str, detail: &str) -> bool {
    let own = words(title);
    let other = words(detail);
    if other.is_empty() {
        return true;
    }
    let shared = other.iter().filter(|word| own.contains(word)).count();
    shared as f32 / other.len() as f32 >= 0.7
}

/// What the progress block shows for `model`.
pub fn view(model: &ProgressModel) -> ProgressView {
    let failure = model.failure.as_ref();
    let title = failure.map(|failure| failure_title(failure.stage));
    ProgressView {
        label: title.map_or_else(|| model.label().to_owned(), str::to_owned),
        count: counts(model),
        percent: model.fraction(),
        indeterminate: model.is_indeterminate(),
        failed: failure.is_some(),
        detail: failure
            .zip(title)
            .filter(|(failure, title)| {
                !failure.message.is_empty() && !repeats_title(title, &failure.message)
            })
            .map(|(failure, _)| failure.message.clone()),
        actions: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bsm_proto::error::ErrorCode;
    use bsm_proto::progress::ProgressFailure;

    fn model(reached: &[Stage]) -> ProgressModel {
        let mut model = ProgressModel::new("s00000001".to_owned(), 7);
        for stage in reached {
            assert!(model.reach(*stage));
        }
        model
    }

    #[test]
    fn the_stage_table_is_bsms_and_the_failures_have_a_title_each() {
        assert_eq!(
            Stage::ALL.iter().map(|stage| stage.weight()).sum::<u32>(),
            100
        );
        for stage in Stage::ALL {
            assert!(!failure_title(stage).is_empty());
            assert!(!stage.label_while_pending().is_empty());
        }
    }

    #[test]
    fn the_view_follows_the_model() {
        let early = view(&model(&[Stage::AuthAccepted, Stage::PamSession]));
        assert_eq!(early.percent, 15);
        assert_eq!(early.label, "Starting the desktop");
        assert!(early.indeterminate && early.count.is_empty() && !early.failed);

        let mut counted = model(&[
            Stage::AuthAccepted,
            Stage::PamSession,
            Stage::HostConnected,
            Stage::GnoblinReady,
        ]);
        assert!(counted.count(Stage::OutputsConfigured, 1, 2));
        let shown = view(&counted);
        assert_eq!(shown.percent, 45);
        assert_eq!(shown.count, "1 of 2");
        assert_eq!(shown.label, "Preparing displays");
        assert!(!shown.indeterminate);

        let all = view(&model(&Stage::ALL));
        assert_eq!(all.percent, 100);
        assert_eq!(all.label, "Ready");
    }

    #[test]
    fn a_failure_shows_its_title_and_the_backends_words_only_when_they_add_something() {
        let mut failed = model(&[Stage::AuthAccepted]);
        failed.fail(ProgressFailure {
            stage: Stage::DesktopReady,
            code: ErrorCode::Timeout,
            message: "The desktop did not draw its first frame in time".to_owned(),
        });
        let shown = view(&failed);
        assert!(shown.failed);
        assert_eq!(shown.label, "The desktop did not draw its first frame");
        assert_eq!(shown.detail, None, "the message repeats the title");

        let mut detailed = model(&[Stage::AuthAccepted]);
        detailed.fail(ProgressFailure {
            stage: Stage::OutputsConfigured,
            code: ErrorCode::OutputNotReady,
            message: "HDMI-A-1 did not accept the mode 3840x2160".to_owned(),
        });
        let shown = view(&detailed);
        assert_eq!(shown.label, "The displays could not be prepared");
        assert_eq!(
            shown.detail.as_deref(),
            Some("HDMI-A-1 did not accept the mode 3840x2160")
        );

        let mut silent = model(&[Stage::AuthAccepted]);
        silent.fail(ProgressFailure {
            stage: Stage::PamSession,
            code: ErrorCode::Internal,
            message: String::new(),
        });
        assert_eq!(view(&silent).detail, None);
    }
}
