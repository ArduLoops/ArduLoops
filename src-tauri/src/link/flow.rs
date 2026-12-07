//! Every OPTICAL_FLOW message from the vehicle, for the optical flow bench check. The live sample keeps only the
//! latest message and the UI sees it at the stream's rate, so a check reading it would lose messages between frames.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use mavlink::dialects::ardupilotmega::OPTICAL_FLOW_DATA;
use serde::Serialize;

/// About 3 minutes at 20 Hz.
const KEEP: usize = 4000;

/// One OPTICAL_FLOW message. ArduPilot sends the flow rate in `flow_rate_x/y` and the flow rate minus the body rate it
/// paired with that flow in `flow_comp_m_x/y` (rad/s, despite the name), so the body rate is their difference.
#[derive(Clone, Copy, Serialize)]
pub struct FlowRow {
    pub seq: u64,
    /// Time the bridge received it, ms since the Unix epoch.
    pub at: u64,
    pub q: u8,
    pub fx: f32,
    pub fy: f32,
    pub bx: f32,
    pub by: f32,
}

static ROWS: Mutex<(u64, VecDeque<FlowRow>)> = Mutex::new((0, VecDeque::new()));

pub fn push(v: &OPTICAL_FLOW_DATA) {
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let Ok(mut g) = ROWS.lock() else { return };
    g.0 += 1;
    let row = FlowRow {
        seq: g.0,
        at,
        q: v.quality,
        fx: v.flow_rate_x,
        fy: v.flow_rate_y,
        bx: v.flow_rate_x - v.flow_comp_m_x,
        by: v.flow_rate_y - v.flow_comp_m_y,
    };
    if g.1.len() >= KEEP {
        g.1.pop_front();
    }
    g.1.push_back(row);
}

/// Rows after `since`, and the last sequence number.
pub fn since(since: u64) -> (u64, Vec<FlowRow>) {
    let Ok(g) = ROWS.lock() else { return (since, Vec::new()) };
    (g.0, g.1.iter().filter(|r| r.seq > since).copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_rate_is_flow_minus_comp() {
        let (start, _) = since(0);
        push(&OPTICAL_FLOW_DATA { quality: 200, flow_rate_x: 0.5, flow_rate_y: -0.2, flow_comp_m_x: 0.1, flow_comp_m_y: 0.3, ..Default::default() });
        let (last, rows) = since(start);
        let r = rows.iter().find(|r| r.seq == last).unwrap();
        assert_eq!((r.q, r.fx, r.fy), (200, 0.5, -0.2));
        assert!((r.bx - 0.4).abs() < 1e-6 && (r.by + 0.5).abs() < 1e-6);
    }
}
