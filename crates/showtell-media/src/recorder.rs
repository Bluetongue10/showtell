//! The recorder state machine. The panel and the floating windows render
//! whatever phase this reports; side effects live in the shell.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Countdown,
    Recording,
    Drawing,
    Paused,
    Processing,
    Review,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// The Space chord or the CLI `toggle`.
    Toggle,
    Start,
    CountdownDone,
    Cancel,
    ToggleDraw,
    TogglePause,
    Stop,
    Processed,
    Failed,
    Retry,
    Open,
    GoIdle,
}

pub fn next(p: Phase, i: Input) -> Option<Phase> {
    use Input as I;
    use Phase as P;
    Some(match (p, i) {
        (P::Idle | P::Review | P::Error, I::Start | I::Toggle) => P::Countdown,
        (P::Countdown, I::CountdownDone) => P::Recording,
        (P::Countdown, I::Cancel | I::Toggle | I::Stop) => P::Idle,
        (P::Recording, I::ToggleDraw) => P::Drawing,
        (P::Drawing, I::ToggleDraw | I::Cancel) => P::Recording,
        (P::Recording | P::Drawing, I::TogglePause) => P::Paused,
        (P::Paused, I::TogglePause) => P::Recording,
        (P::Recording | P::Drawing | P::Paused, I::Toggle | I::Stop) => P::Processing,
        (P::Processing, I::Processed) => P::Review,
        (P::Processing, I::Failed) => P::Error,
        // From Review, to transcribe a recording whose transcription failed.
        (P::Error | P::Review, I::Retry) => P::Processing,
        (P::Idle | P::Review | P::Error, I::Open) => P::Review,
        (P::Review | P::Error, I::GoIdle) => P::Idle,
        _ => return None,
    })
}

pub fn is_capturing(p: Phase) -> bool {
    matches!(p, Phase::Recording | Phase::Drawing | Phase::Paused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walkthrough_round_trip() {
        let mut p = Phase::Idle;
        for i in [Input::Toggle, Input::CountdownDone, Input::ToggleDraw, Input::ToggleDraw, Input::TogglePause, Input::TogglePause, Input::Toggle, Input::Processed] {
            p = next(p, i).unwrap_or_else(|| panic!("{p:?} rejects {i:?}"));
        }
        assert_eq!(p, Phase::Review);
    }

    #[test]
    fn pause_turns_off_drawing_and_stop_works_from_pause() {
        assert_eq!(next(Phase::Drawing, Input::TogglePause), Some(Phase::Paused));
        assert_eq!(next(Phase::Paused, Input::ToggleDraw), None);
        assert_eq!(next(Phase::Paused, Input::Toggle), Some(Phase::Processing));
    }

    #[test]
    fn a_recording_in_review_can_be_processed_again() {
        assert_eq!(next(Phase::Review, Input::Retry), Some(Phase::Processing));
        assert_eq!(next(Phase::Idle, Input::Retry), None);
    }

    #[test]
    fn processing_ignores_the_toggle_chord() {
        assert_eq!(next(Phase::Processing, Input::Toggle), None);
    }
}
