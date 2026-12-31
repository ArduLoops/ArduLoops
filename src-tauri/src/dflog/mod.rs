//! DataFlash BIN reader. Messages are decoded from the log's own FMT records.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::db::data_dir;
use crate::outline::note;

// Local log list, inspect, schema, query, and the compute entry.
include!("catalog.rs");

// Desired/actual tracking, step fit, and frequency response.
include!("track.rs");

// Gyro spectrum and the FFT.
include!("spectrum.rs");

// DataFlash decode, names, and summaries.
include!("parse.rs");

// The sentences of the findings, in the app's phrase catalog.
include!("say.rs");

// World Magnetic Model (WMM) lookup.
include!("wmm.rs");

// MAGFit compass calibration.
include!("magfit.rs");

// FilterReview gyro noise and notch filter optimization.
include!("filter_review.rs");

// Hardware report and flight safety audit.
include!("audit.rs");

// Loss of control, and what comes after it.
include!("control.rs");

// What the firmware itself reported, and the known bugs of its release.
include!("reports.rs");

// Motor balance and thrust loss diagnostics.
include!("motors.rs");

// PIDReview stability margins and rate tuning.
include!("pid_review.rs");

// The gains PIDReview proposes, and the oscillation it looks for.
include!("pid_advice.rs");

// Flight score: the measures of the scan and their 0..100.
include!("score.rs");

// Logs table: per-file scan, changes, delete to the Recycle Bin.
include!("scan.rs");

// A saved board made from a flight log.
include!("board.rs");

// Findings: the log tools run once per stored log, cached per file hash.
include!("findings.rs");

// Share: anonymised copies in a .zip.
include!("share.rs");

// Tests.
include!("tests.rs");

// Log corpus dump for regression checks.
include!("corpus.rs");
