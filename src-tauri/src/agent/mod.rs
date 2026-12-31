//! Local AI assistant: provider keys, chats, proposals, and audit.
//! The API key never leaves this process in an HTTP response.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::thread;
use std::fs;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::data_dir;
use crate::outline::note;
use crate::link::{Cmd, Sample};

thread_local! {
    /// The saved board open on screen for the turn running on this thread (its controller key), or "".
    static OPEN_BOARD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn set_open_board(key: &str) {
    OPEN_BOARD.with(|b| *b.borrow_mut() = key.to_string());
}

fn open_board() -> Option<String> {
    let key = OPEN_BOARD.with(|b| b.borrow().clone());
    (!key.is_empty()).then_some(key)
}

/// The saved parameter set of the board open on screen. Nothing when no board is open.
fn open_board_params() -> Option<crate::db::ParamCache> {
    crate::db::board_saved_params(&open_board()?).ok().flatten()
}

include!(concat!(env!("OUT_DIR"), "/skills.rs"));

// Live turn: generation, stop, and the status the UI polls.
include!("live.rs");

// Chat storage, provider keys, and the /ai routes.
include!("route.rs");

// Folded chat context and the recent-turn window.
include!("context.rs");

// Proposals, steer notes, and safe mode.
include!("decide.rs");

// Waiting for connect, reboot, or disconnect.
include!("link_wait.rs");

// Waiting for a USB flash to finish.
include!("flash_wait.rs");

// Tool descriptions.
include!("schema.rs");

// Skills: which tools a chat declares, and loading more.
include!("skills.rs");

// The simulator this app runs.
include!("sitl_tools.rs");

// Tool dispatch and the log jobs.
include!("dispatch.rs");

// Parameter writes, firmware calls, and tool batches.
include!("actions.rs");

// The vehicle's mission: read it, and edits that wait for a card.
include!("mission.rs");

// Model list prices for turns on the user's own key.
include!("prices.rs");

// The model loop and provider requests.
include!("converse.rs");

// Images attached to a message.
include!("images.rs");

// Hosted subscription: session, quota, and the provider proxy.
include!("hosted.rs");

// Ratings of assistant turns.
include!("feedback.rs");

// Tests.
include!("tests.rs");
