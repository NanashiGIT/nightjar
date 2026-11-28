//! The host's stream extras the Control Center offers on the TV, kept as the desktop keeps them
//! (`desktop-media/src/stream/quick_suspend.rs`, `dvr.rs`): Quick Suspend pauses the game on the
//! PC (control message 0x554B), Instant Replay saves the PC's last moments or records
//! (0x554A). Each is offered only when the stream announced its message.

use nightjar_policy::quick_suspend as policy;
use rubylight_protocol::quick_suspend::{
    ClientRequest, HostState as SuspendReport, Op as SuspendOp, State as Suspend,
};
use rubylight_protocol::stream_dvr::{
    ClipResult, HostState as ReplayReport, Op as ReplayOp, Outcome, Request as ReplayRequest,
    State as Replay,
};

#[derive(Default)]
pub struct QuickSuspend {
    pub offered: bool,
    state: Option<Suspend>,
    last_id: u32,
}

fn suspend_name(state: Suspend) -> &'static str {
    match state {
        Suspend::Unavailable => "unavailable",
        Suspend::Ready => "ready",
        Suspend::Suspended => "suspended",
        Suspend::Resuming => "resuming",
        Suspend::Refused => "refused",
    }
}

impl QuickSuspend {
    pub fn request(&mut self, op: SuspendOp) -> ClientRequest {
        self.last_id = self.last_id.wrapping_add(1).max(1);
        ClientRequest {
            flags: 0,
            request_id: self.last_id,
            op,
        }
    }

    /// The Power card: `Some(false)` offers Suspend game, `Some(true)` Resume game.
    pub fn tile(&self) -> Option<bool> {
        let name = suspend_name(self.state?);
        policy::tile(name).map(|_| policy::paused(name))
    }

    pub fn op_for(id: &str) -> SuspendOp {
        if id == policy::RESUME_TILE {
            SuspendOp::Resume
        } else {
            SuspendOp::Suspend
        }
    }

    pub fn is_tile(id: &str) -> bool {
        id == policy::RESUME_TILE || id == policy::SUSPEND_TILE
    }

    /// Takes the host's answer; the line to show, if any.
    pub fn answered(&mut self, report: SuspendReport) -> Option<&'static str> {
        if report.state == Suspend::Refused {
            let ours = report.request_id != 0 && report.request_id == self.last_id;
            return ours.then(|| policy::refusal(report.reason.as_str()).en);
        }
        let was_paused = self
            .state
            .is_some_and(|s| policy::paused(suspend_name(s)));
        self.state = Some(report.state);
        if policy::paused(suspend_name(report.state)) && !was_paused {
            return Some(policy::PAUSED.en);
        }
        (was_paused && report.state == Suspend::Ready).then_some(policy::RESUMED.en)
    }
}

#[derive(Default)]
pub struct InstantReplay {
    pub offered: bool,
    state: Option<Replay>,
    last_id: u32,
}

impl InstantReplay {
    pub fn request(&mut self, op: ReplayOp) -> ReplayRequest {
        self.last_id = self.last_id.wrapping_add(1).max(1);
        // 0: the clip length the host is set to.
        ReplayRequest {
            request_id: self.last_id,
            op,
            duration_secs: 0,
        }
    }

    /// The Clips cards: `Some(recording)` while the host offers clips for this stream.
    pub fn offer(&self) -> Option<bool> {
        let usable = !matches!(self.state, None | Some(Replay::Off | Replay::Unsupported));
        (self.offered && usable).then_some(self.state == Some(Replay::Recording))
    }

    pub fn recording(&self) -> bool {
        self.state == Some(Replay::Recording)
    }

    pub fn state(&mut self, report: ReplayReport) {
        self.state = Some(report.state);
    }

    pub fn clip(&self, clip: &ClipResult) -> String {
        match clip.outcome {
            Outcome::Saved if clip.duration_secs > 0 => {
                format!("Clip saved on the PC ({} s).", clip.duration_secs)
            }
            Outcome::Saved => "Clip saved on the PC.".to_owned(),
            Outcome::Refused => "The PC didn’t save the clip.".to_owned(),
            Outcome::Failed => "Saving the clip failed on the PC.".to_owned(),
        }
    }
}
