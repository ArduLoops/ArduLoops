// The ArduPilot source of one release tag on disk, for searches over the whole tree.
//
// The tag's archive is read as a stream and only the text files under ArduCopter, ArduPlane, Rover and libraries are
// written out (about 35 MB). The archive itself is never stored. A signed-in app reads the archive the account's
// server has already cut down to those files (about 8 MB); otherwise, or when that fails, codeload.github.com's
// whole archive (about 320 MB).
// A tag is complete once its folder holds `files.txt`; a download writes into `<tag>.part` and renames it at the end,
// so a broken download leaves nothing that looks complete. The newest few tags are kept.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Copter, Plane and Rover at one release, and master.
const KEEP_TAGS: usize = 4;
/// A text file larger than this is a data dump (meshes, logs), not source to search.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const ROOTS: [&str; 4] = ["ArduCopter/", "ArduPlane/", "Rover/", "libraries/"];

enum State {
    /// Bytes read so far, and the size of the archive in MB; 0 while the account's server prepares it.
    Downloading(Arc<AtomicU64>, Arc<AtomicU64>),
    Failed(String),
}

fn states() -> &'static Mutex<HashMap<String, State>> {
    static STATES: OnceLock<Mutex<HashMap<String, State>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn safe_name(tag: &str) -> String {
    tag.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

fn base_dir() -> PathBuf {
    crate::db::data_dir().join("cache").join("source")
}

fn tag_dir(tag: &str) -> PathBuf {
    base_dir().join(safe_name(tag))
}

/// How long a copy of a branch stands in for it. A release tag never changes; `master` moves every day.
const BRANCH_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// Whether `tag` is a branch, which moves, and not a release tag.
pub(crate) fn moves(tag: &str) -> bool {
    tag == "master"
}

/// Whether a file written for `tag` still stands: always for a release tag, for `age` for a branch.
pub(crate) fn still_stands(tag: &str, file: &Path, age: Duration) -> bool {
    !moves(tag) || fs::metadata(file).and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|old| old < age)
}

/// The folder of a complete tag, or None. A branch's copy past its age is not complete: the next search reads it again.
pub(crate) fn ready(tag: &str) -> Option<PathBuf> {
    let dir = tag_dir(tag);
    let list = dir.join("files.txt");
    (list.is_file() && still_stands(tag, &list, BRANCH_AGE)).then_some(dir)
}

/// The repository paths of a complete tag's files.
pub(crate) fn files(tag: &str) -> Option<Vec<String>> {
    let dir = ready(tag)?;
    let list = fs::read_to_string(dir.join("files.txt")).ok()?;
    Some(list.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
}

/// One file of a complete tag, read from disk. None when the tag is not on disk or the file was not kept.
pub(crate) fn read(tag: &str, path: &str) -> Option<String> {
    let dir = ready(tag)?;
    if path.contains("..") || path.contains('\\') {
        return None;
    }
    fs::read_to_string(dir.join(path)).ok()
}

fn keep(path: &str, size: u64) -> bool {
    ROOTS.iter().any(|root| path.starts_with(root))
        && size <= MAX_FILE_BYTES
        && !path.contains("..")
        && !crate::research::is_binary_path(path)
}

/// Starts the download of `tag` on its own thread unless it is on disk or already downloading.
pub(crate) fn start(tag: &str) {
    if ready(tag).is_some() {
        return;
    }
    let Ok(mut map) = states().lock() else { return };
    if matches!(map.get(tag), Some(State::Downloading(..))) {
        return;
    }
    let bytes = Arc::new(AtomicU64::new(0));
    let total = Arc::new(AtomicU64::new(0));
    map.insert(tag.to_string(), State::Downloading(bytes.clone(), total.clone()));
    drop(map);
    let tag = tag.to_string();
    std::thread::spawn(move || {
        let outcome = download(&tag, &bytes, &total);
        if let Ok(mut map) = states().lock() {
            match outcome {
                Ok(()) => {
                    map.remove(&tag);
                }
                Err(error) => {
                    map.insert(tag.clone(), State::Failed(error));
                }
            }
        }
    });
}

/// Waits up to `wait` for `tag` to be on disk, starting its download when needed. `progress` gets the bytes read so
/// far and the archive's size in MB while it waits, and stops the wait by returning false. The error says how far it got.
pub(crate) fn wait_ready(tag: &str, wait: Duration, progress: &dyn Fn(u64, u64) -> bool) -> Result<PathBuf, String> {
    if let Some(dir) = ready(tag) {
        return Ok(dir);
    }
    // A failed download is tried again by the next search.
    if let Ok(mut map) = states().lock() {
        if matches!(map.get(tag), Some(State::Failed(_))) {
            map.remove(tag);
        }
    }
    start(tag);
    let until = Instant::now() + wait;
    loop {
        if let Some(dir) = ready(tag) {
            return Ok(dir);
        }
        let status = states().lock().ok().and_then(|map| match map.get(tag) {
            Some(State::Downloading(bytes, total)) => Some(Ok((bytes.load(Ordering::Relaxed), total.load(Ordering::Relaxed)))),
            Some(State::Failed(error)) => Some(Err(error.clone())),
            None => None,
        });
        match status {
            Some(Err(error)) => return Err(format!("the download of the whole source failed: {error}")),
            Some(Ok((_, 0))) if Instant::now() >= until => {
                return Err(format!("the whole source of {tag} is still being prepared for this device, the first time for this release"))
            }
            Some(Ok((bytes, total))) if Instant::now() >= until => {
                return Err(format!(
                    "the whole source of {tag} is still downloading ({} of about {total} MB)",
                    bytes / 1_000_000
                ))
            }
            None if Instant::now() >= until => return Err("the whole source is not on this device".into()),
            Some(Ok((bytes, total))) => {
                if !progress(bytes, total) {
                    return Err(format!("the wait for the whole source of {tag} was stopped; its download goes on"));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            _ => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

struct Counting<R> {
    inner: R,
    bytes: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

const WHOLE_ARCHIVE_MB: u64 = 320;

/// The address of the archive the account's server cut down, and its size in MB; none when not signed in or when the
/// server could not prepare it.
fn cut_down_address(tag: &str) -> Option<(String, u64)> {
    if !crate::agent::signed_in() {
        return None;
    }
    // The first request for a tag waits while the server reads the whole archive once.
    let reply = crate::agent::cloud_post_within("/v1/source", &serde_json::json!({ "tag": tag }), 300).ok()?;
    let url = reply["url"].as_str()?.to_string();
    let mb = reply["bytes"].as_u64().map(|b| b.div_ceil(1_000_000)).unwrap_or(8);
    Some((url, mb))
}

fn download(tag: &str, bytes: &Arc<AtomicU64>, total: &Arc<AtomicU64>) -> Result<(), String> {
    if let Some((url, mb)) = cut_down_address(tag) {
        total.store(mb, Ordering::Relaxed);
        if fetch(tag, &url, bytes).is_ok() {
            return Ok(());
        }
        bytes.store(0, Ordering::Relaxed);
    }
    total.store(WHOLE_ARCHIVE_MB, Ordering::Relaxed);
    fetch(tag, &format!("https://codeload.github.com/ArduPilot/ardupilot/tar.gz/{tag}"), bytes)
}

fn fetch(tag: &str, url: &str, bytes: &Arc<AtomicU64>) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .build();
    let response = agent.get(url).call().map_err(|e| e.to_string())?;
    let reader = Counting { inner: response.into_reader(), bytes: bytes.clone() };
    let part = base_dir().join(format!("{}.part", safe_name(tag)));
    fs::remove_dir_all(&part).ok();
    fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    let written = extract(reader, &part);
    let written = match written {
        Ok(list) => list,
        Err(error) => {
            fs::remove_dir_all(&part).ok();
            return Err(error);
        }
    };
    fs::write(part.join("files.txt"), written.join("\n")).map_err(|e| e.to_string())?;
    let dir = tag_dir(tag);
    fs::remove_dir_all(&dir).ok();
    fs::rename(&part, &dir).map_err(|e| e.to_string())?;
    prune();
    Ok(())
}

/// Writes the kept files of a `.tar.gz` stream under `out`, and returns their repository paths. The archive's first
/// path component (`ardupilot-<tag>/`) is dropped.
fn extract<R: Read>(reader: R, out: &Path) -> Result<Vec<String>, String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(reader));
    let mut written = Vec::new();
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let full = entry.path().map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let Some((_, path)) = full.split_once('/') else { continue };
        if !keep(path, entry.size()) {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.contains(&0) {
            continue;
        }
        let target = out.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&target, &data).map_err(|e| e.to_string())?;
        written.push(path.to_string());
    }
    if written.is_empty() {
        return Err("the archive held no source files".into());
    }
    written.sort();
    Ok(written)
}

/// Keeps the newest complete tags and removes the rest, with any leftover partial download.
fn prune() {
    let Ok(read) = fs::read_dir(base_dir()) else { return };
    let mut complete: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".part") {
            let busy = states().lock().map(|map| map.keys().any(|tag| format!("{}.part", safe_name(tag)) == name)).unwrap_or(true);
            if !busy {
                fs::remove_dir_all(&path).ok();
            }
            continue;
        }
        if let Ok(meta) = fs::metadata(path.join("files.txt")) {
            complete.push((meta.modified().unwrap_or(std::time::UNIX_EPOCH), path));
        }
    }
    complete.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in complete.into_iter().skip(KEEP_TAGS) {
        fs::remove_dir_all(path).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, *data).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    #[ignore = "reads an archive cut down by arduloops-api, named in ARDULOOPS_CUT_ARCHIVE"]
    fn an_archive_cut_down_by_the_server_extracts_the_same_way() {
        let path = std::env::var("ARDULOOPS_CUT_ARCHIVE").expect("ARDULOOPS_CUT_ARCHIVE");
        let out = std::env::temp_dir().join("arduloops-cut-archive-test");
        fs::remove_dir_all(&out).ok();
        let written = extract(fs::File::open(path).unwrap(), &out).unwrap();
        println!("{} files", written.len());
        assert!(written.iter().any(|p| p == "libraries/AP_Vehicle/AP_Vehicle.cpp"));
        fs::remove_dir_all(&out).ok();
    }

    #[test]
    fn only_source_text_under_the_vehicle_and_library_folders_is_written() {
        let archive = tar_gz(&[
            ("ardupilot-Copter-4.7.3/ArduCopter/takeoff_check.cpp", b"void Copter::takeoff_check() {}\n"),
            ("ardupilot-Copter-4.7.3/libraries/AP_Vehicle/AP_Vehicle.cpp", b"bool AP_Vehicle::motors_takeoff_check() {}\n"),
            ("ardupilot-Copter-4.7.3/libraries/AP_HAL_ChibiOS/hwdef/X/board.png", b"\x89PNG"),
            ("ardupilot-Copter-4.7.3/libraries/AP_Foo/blob.dat", b"a\0b"),
            ("ardupilot-Copter-4.7.3/Tools/autotest/arducopter.py", b"print()\n"),
        ]);
        let out = std::env::temp_dir().join(format!("arduloops-source-test-{}", std::process::id()));
        fs::remove_dir_all(&out).ok();
        fs::create_dir_all(&out).unwrap();
        let written = extract(archive.as_slice(), &out).unwrap();
        assert_eq!(written, vec!["ArduCopter/takeoff_check.cpp", "libraries/AP_Vehicle/AP_Vehicle.cpp"]);
        assert!(fs::read_to_string(out.join("libraries/AP_Vehicle/AP_Vehicle.cpp")).unwrap().contains("motors_takeoff_check"));
        fs::remove_dir_all(&out).ok();
    }
}
