// Log corpus dump for regression checks: every log tool on every log, one JSON file per log.
// Ignored test; ARDULOOPS_CORPUS names the folders (label=dir;...) and ARDULOOPS_CORPUS_OUT the output folder.
// ARDULOOPS_CORPUS_TOOLS (audit,filter_review,...) runs only those tools.

#[cfg(test)]
mod corpus_dump {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    fn bins(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                bins(&path, out);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")) {
                out.push(path);
            }
        }
    }

    /// One tool, with its time and a panic turned into an error.
    fn run(f: impl FnOnce() -> Value) -> (Value, f64) {
        let t0 = std::time::Instant::now();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
            .unwrap_or_else(|e| {
                let msg = e.downcast_ref::<String>().cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                json!({ "panic": msg })
            });
        (res, t0.elapsed().as_secs_f64() * 1000.0)
    }

    fn dump(bytes: &[u8]) -> (Value, Value) {
        let mut ms = serde_json::Map::new();
        let mut out = serde_json::Map::new();
        let only = std::env::var("ARDULOOPS_CORPUS_TOOLS").ok();
        let mut put = |name: &str, tool: &dyn Fn() -> Value| {
            if only.as_ref().is_some_and(|only| !only.split(',').any(|tool| tool.trim() == name)) {
                return;
            }
            let (res, t) = run(tool);
            out.insert(name.into(), res);
            ms.insert(name.into(), json!((t * 10.0).round() / 10.0));
        };
        put("audit", &|| audit_bytes(bytes));
        put("filter_review", &|| filter_review_bytes(bytes, None, None));
        for axis in ["roll", "pitch", "yaw"] {
            put(&format!("pid_review_{axis}"), &|| pid_review_bytes(bytes, Some(axis), None, None));
        }
        put("magfit", &|| magfit_bytes(bytes, 1, "iron", "current", true, None, None, None, None));
        put("motor_balance", &|| motor_balance_bytes(bytes, None, None));
        put("scan", &|| {
            let (scan, _) = scan_bytes(bytes);
            json!({ "score": flight_score(&scan), "scan": scan })
        });
        (Value::Object(out), Value::Object(ms))
    }

    /// `ARDULOOPS_CORPUS`: `label=dir` entries split by `;`. `ARDULOOPS_CORPUS_OUT`: the output folder.
    #[test]
    #[ignore]
    fn log_corpus_dump() {
        let corpus = std::env::var("ARDULOOPS_CORPUS").expect("ARDULOOPS_CORPUS");
        let out_dir = PathBuf::from(std::env::var("ARDULOOPS_CORPUS_OUT").expect("ARDULOOPS_CORPUS_OUT"));
        let mut jobs: Vec<(String, PathBuf)> = Vec::new();
        for entry in corpus.split(';').filter(|s| !s.trim().is_empty()) {
            let (label, dir) = entry.split_once('=').expect("label=dir");
            let root = PathBuf::from(dir.trim());
            let mut files = Vec::new();
            bins(&root, &mut files);
            for file in files {
                let rel = file.strip_prefix(&root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
                jobs.push((format!("{}/{}", label.trim(), rel), file));
            }
        }
        let total = jobs.len();
        let jobs = Arc::new(Mutex::new(jobs.into_iter()));
        let timing = Arc::new(Mutex::new(serde_json::Map::new()));
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        let handles: Vec<_> = (0..threads).map(|_| {
            let jobs = jobs.clone();
            let timing = timing.clone();
            let out_dir = out_dir.clone();
            std::thread::spawn(move || loop {
                let Some((key, path)) = jobs.lock().unwrap().next() else { break };
                let bytes = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!("skip {key}: {e}");
                        continue;
                    }
                };
                let (res, ms) = dump(&bytes);
                let file = out_dir.join(format!("{key}.json"));
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, serde_json::to_string_pretty(&res).unwrap()).unwrap();
                timing.lock().unwrap().insert(key.clone(), ms);
                eprintln!("done {key}");
            })
        }).collect();
        for h in handles {
            h.join().unwrap();
        }
        let timing = Value::Object(std::mem::take(&mut *timing.lock().unwrap()));
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("_timing.json"), serde_json::to_string_pretty(&timing).unwrap()).unwrap();
        eprintln!("{total} logs");
    }
}
