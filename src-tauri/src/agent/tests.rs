// Tests.


#[cfg(test)]
mod link_wait_tests {
        use super::{archive_chats, delete_chats, list_chats, late_steers_to_turn, open_work_plan, work_plan, work_plan_brief, arm_warming_up, admit_chart, alt_reached, ends_with_buttons, catalog_brief, clean_f32, list_logs_brief, new_lines, round_floats, vehicle_logs_brief, append_steer, assistant_from_calls, attached_log_board_note, image_file, image_ids, store_image, turn_images, user_message, keep_call_chunk, settled_message, tool_args, attached_log_note, batch_token, adopt_live, begin_live, call_again, call_provider, change_detail, chat_tools, claim_steers_through, compact_prompt, connect_already_up, conversation_prompt, default_model, drain_steers, end_live, failure_body, fit_result, gen_halted, halt_turn, link_fresh, live_buffer, live_fields, live_reply, live_status, live_thinking, live_thought, load_secrets, log_download_wait_s, next_fold_turn, note_stopped_turns_on, note_tool, outcome_item, plan_context, provider_failure, provider_model, provider_turn, reasoning_effort, render_context, scrub_chart, show_live, shown_reply, stamp_live, take_leaked_calls, Texts, tool_schema, tool_text, turn_halted, turn_is_live, turn_options, ui_notes, motor_scope, osd_screens, wizard_frame_ok, wizard_line, wizard_name_ok, wizard_vehicles, stick_rest, parse_mav_cmd_spec, xml_block, ChartBook, ChartSlot, MsgRow, PAUSED_TURN, SKILL_ROOT, setup_view_body, setup_status, SETUP_STATUS};
    use crate::link::Sample;
    use rusqlite::Connection;
    use serde_json::{json, Value};

    #[test]
    fn an_altitude_target_is_reached_from_the_side_it_starts_on() {
        // Landing from 10 m to 0.2 m is not reached at 10 m.
        assert!(!alt_reached(Some(10.0), 10.0, 0.2));
        assert!(alt_reached(Some(10.0), 0.4, 0.2));
        // Climbing to 10 m counts from 9.5 m, not at the ground.
        assert!(!alt_reached(Some(0.0), 0.1, 10.0));
        assert!(alt_reached(Some(0.0), 9.6, 10.0));
        assert!(alt_reached(Some(0.0), 12.0, 10.0));
        // Already there, or no starting altitude: nearness only.
        assert!(alt_reached(Some(10.1), 10.2, 10.0));
        assert!(!alt_reached(None, 5.0, 10.0));
    }

    #[test]
    fn a_tool_reports_only_the_status_lines_its_action_brought() {
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let t = |xs: &[&str], seen: Option<u64>| Texts { lines: v(xs), seen };
        let before = t(&["Need Position Estimate", "Need Position Estimate", "EKF3 IMU0 is using GPS"], None);
        let now = t(&["Arming motors", "Need Position Estimate", "Need Position Estimate", "EKF3 IMU0 is using GPS"], None);
        assert_eq!(new_lines(&before, &now, 5), v(&["Arming motors"]));
        assert!(new_lines(&before, &before, 5).is_empty());
        // Nothing seen before: the newest lines, capped.
        let none = t(&[], None);
        assert_eq!(new_lines(&none, &now, 2), v(&["Arming motors", "Need Position Estimate"]));
        // A repeated line is said once.
        assert_eq!(new_lines(&none, &now, 5), v(&["Arming motors", "Need Position Estimate", "EKF3 IMU0 is using GPS"]));
        // With the link's count, a line a script repeats each second does not hide what came with it.
        let before = t(&["Battery: 12.60V", "Battery: 12.60V", "Battery: 12.60V"], Some(40));
        let now = t(&["Battery: 12.60V", "RC link lost", "Battery: 12.60V", "Battery: 12.60V", "Battery: 12.60V"], Some(42));
        assert_eq!(new_lines(&before, &now, 5), v(&["Battery: 12.60V", "RC link lost"]));
        let quiet = t(&["Battery: 12.60V", "Battery: 12.60V", "Battery: 12.60V", "Battery: 12.60V"], Some(41));
        assert_eq!(new_lines(&before, &quiet, 5), v(&["Battery: 12.60V"]), "a repeat that arrived is reported once");
        assert!(new_lines(&before, &before, 5).is_empty());
    }

    #[test]
    fn the_board_list_says_shared_ids_once_and_keeps_the_asked_board() {
        let rows: Vec<Value> = ["CubeOrange", "CubeOrangePlus", "MatekH743"].iter()
            .map(|b| json!({"id": b, "name": b, "vehicle_id": "copter", "version_id": "v1"}))
            .collect();
        let out = catalog_brief(&json!({"resource": "boards", "board_id": "CubeOrange"}), json!({"result": rows}));
        assert_eq!(out["vehicle_id"], "copter");
        assert_eq!(out["version_id"], "v1");
        assert_eq!(out["boards"], json!(["CubeOrange", "CubeOrangePlus"]));
        assert_eq!(out["exact"], true);
        assert_eq!(out["total"], 3);
        let versions = json!({"result": [
            {"id": "a-1", "name": "4.7.3", "type": "stable", "vehicle_id": "copter", "commit_ref": "d9c5", "remote": {"url": "https://github.com/ardupilot/ardupilot.git"}},
        ]});
        let out = catalog_brief(&json!({"resource": "versions"}), versions);
        assert_eq!(out["result"], json!([{"id": "a-1", "name": "4.7.3", "type": "stable"}]));
    }

    #[test]
    fn the_vehicle_log_list_is_newest_first_with_a_readable_time() {
        let rows: Vec<Value> = (1..=40u64).map(|id| json!({"id": id, "size": 4096 * id, "time_utc": if id == 40 { 0 } else { 1_796_400_000 + id }, "num_logs": 40, "last_log_num": 40})).collect();
        let out = vehicle_logs_brief(json!({"ok": true, "logs": rows}), 3, &Sample::empty());
        assert_eq!(out["count"], 40);
        assert_eq!(out["shown"], 3);
        let logs = out["logs"].as_array().unwrap();
        assert_eq!(logs[0]["id"], 40);
        assert!(logs[0]["time"].is_null());
        assert_eq!(logs[1], json!({"id": 39, "size": 4096 * 39, "time": "2026-12-04T16:00:39Z"}));
    }

    #[test]
    fn a_parameter_hidden_by_its_group_comes_with_the_switch() {
        let values = [("CUST_ROT_ENABLE", 0.0), ("BATT_MONITOR", 4.0), ("BATT2_MONITOR", 0.0), ("INS_HNTCH_ENABLE", 1.0), ("INS_HNTCH_FREQ", 80.0)];
        let seen = |value: f64| super::SeenParam { value, live: true, default: None };
        let book = super::ParamBook { linked: true, saved_at: None, frame: "copter".into(), board_name: String::new(), values: values.iter().map(|(name, value)| (name.to_string(), seen(*value))).collect() };
        let names = ["INS_HNTCH_FREQ", "CUST_ROT1_YAW", "BATT2_CAPACITY", "BATT_SHUNT", "SPRAY_SPINNER", "NO_SUCH_NAME"].map(str::to_string);
        let read = super::param_rows(&book, &names);
        let row = |at: usize| (read["params"][at]["group_switch"].clone(), read["params"][at]["switch_value"].clone());
        assert_eq!(read["params"][0]["value"], 80.0);
        assert_eq!(row(1), (json!("CUST_ROT_ENABLE"), json!(0.0)));
        assert_eq!(row(2), (json!("BATT2_MONITOR"), json!(0.0)));
        // The group is on and another driver runs.
        assert_eq!(row(3), (json!("BATT_MONITOR"), json!(4.0)));
        // The vehicle does not list the switch either: a build without the feature.
        assert_eq!(row(4), (json!("SPRAY_ENABLE"), Value::Null));
        assert_eq!(read["params"][5], json!({ "name": "NO_SUCH_NAME", "known": false }));
    }

    #[test]
    fn an_unknown_log_comes_back_with_the_list_read_just_then() {
        let body = json!({"error": "The board has no log 5; the list just read has logs 7", "id": 5, "count": 1,
            "logs": [{"id": 7, "size": 6_650_000, "time_utc": 0, "num_logs": 1, "last_log_num": 7}]});
        let out = vehicle_logs_brief(body, 30, &Sample::empty());
        assert!(out["error"].as_str().unwrap().contains("no log 5"));
        assert_eq!(out["logs"], json!([{"id": 7, "size": 6_650_000, "time": null}]));
        assert_eq!(out["count"], 1);
    }

    #[test]
    fn a_log_float_keeps_six_significant_digits_and_an_integer_stays() {
        let mut v = json!({"max": 0.006351059768348932, "mean": 1000.0, "t": 51.733465123, "start_us": 1946721, "big": 1946721.75, "list": [0.123456789]});
        round_floats(&mut v, 6);
        assert_eq!(v, json!({"max": 0.00635106, "mean": 1000.0, "t": 51.7335, "start_us": 1946721, "big": 1946721.8, "list": [0.123457]}));
    }

    #[test]
    fn a_reply_sent_with_its_buttons_ends_the_turn() {
        let buttons = vec![("suggest_next".to_string(), json!({}))];
        assert!(ends_with_buttons("About 13 minutes.", &buttons));
        assert!(!ends_with_buttons("  ", &buttons), "buttons alone: the reply is still to come");
        let mixed = vec![("suggest_next".to_string(), json!({})), ("get_param".to_string(), json!({}))];
        assert!(!ends_with_buttons("Reading it.", &mixed), "another call needs its result read");
        assert!(!ends_with_buttons("Done.", &[]));
        let closing = vec![("work_plan".to_string(), json!({})), ("suggest_next".to_string(), json!({}))];
        assert!(ends_with_buttons("Done.", &closing));
        assert!(!ends_with_buttons("Starting.", &closing[..1]), "a plan alone also opens the work");
        assert!(ends_with_buttons("Done.", &[("work_plan".to_string(), json!({"with_reply": true}))]));
    }

    #[test]
    fn a_work_plan_is_replaced_whole_and_ends_with_its_turn() {
        let row = |id: i64, role: &str, body: String| MsgRow { id, role: role.into(), body };
        let call = |id: i64, args: Value| row(id, "tool", json!({"name": "work_plan", "input": args, "output": work_plan(&args)}).to_string());
        let first = json!({"steps": [{"text": "Read the board", "status": "active"}, {"text": "Flash", "status": "active"}, {"text": " ", "status": "done"}]});
        let clean = work_plan(&first);
        assert_eq!(clean["steps"], json!([{"text": "Read the board", "status": "active"}, {"text": "Flash", "status": "pending"}]), "one step is open, an empty one is left out");
        assert_eq!(work_plan_brief(&clean, true), json!({"ok": true, "steps_left": 2}));

        let mut rows = vec![row(1, "user", "move it".into()), call(2, first)];
        rows.push(call(3, json!({"change": "no bootloader", "steps": [
            {"text": "Read the board", "status": "done"}, {"text": "Backup", "status": "active"}, {"text": "Flash", "status": "dropped"}]})));
        // A rejected call leaves the plan as it was.
        rows.push(call(4, json!({})));
        // A note taken by the running turn is stored as a user message, and a card ends the run but not the turn.
        rows.push(row(5, "user", "the note".into()));
        rows.push(row(6, "work", json!({"ms": 1, "waits": true}).to_string()));
        let block = open_work_plan(&rows);
        assert_eq!(block, "<work_plan>\n1. [done] Read the board\n2. [active] Backup\n3. [dropped] Flash\n</work_plan>\n");
        assert!(!render_context(&plan_context(&rows[..4])).contains("Backup"), "the history does not repeat the plan");

        rows.push(call(40, json!({"steps": [{"text": "Backup", "status": "done"}]})));
        assert_eq!(open_work_plan(&rows), "", "a finished plan is not sent");

        rows.push(call(41, json!({"steps": [{"text": "Flash", "status": "active"}]})));
        assert!(!open_work_plan(&rows).is_empty());
        rows.push(row(42, "work", json!({"ms": 1}).to_string()));
        rows.push(row(43, "assistant", PAUSED_TURN.into()));
        rows.push(row(44, "user", "go on".into()));
        assert!(!open_work_plan(&rows).is_empty(), "a pause at the tool limit keeps the plan");
        rows.push(row(45, "work", json!({"ms": 1}).to_string()));
        rows.push(row(46, "assistant", "Done.".into()));
        rows.push(row(47, "user", "another question".into()));
        assert_eq!(open_work_plan(&rows), "", "the next turn starts without a plan");
    }

    #[test]
    fn a_number_from_an_f32_is_its_shortest_decimal_a_unix_time_whole_seconds_and_others_stay() {
        let mut v = json!({"p": 0.13500000536441803, "d": [0.003599999938160181], "lat": 47.3977419, "half": 0.5, "n": 3, "row": {"received_at": 1796412891.4668863, "duration_at": 2.5}});
        clean_f32(&mut v);
        assert_eq!(v, json!({"p": 0.135, "d": [0.0036], "lat": 47.3977419, "half": 0.5, "n": 3, "row": {"received_at": 1796412891, "duration_at": 2.5}}));
    }

    #[test]
    fn the_feature_catalog_is_ids_by_category_until_one_category_is_asked() {
        let row = |id: &str, cat: &str, on: bool, deps: Value| json!({"board_id": "CubeOrange", "category": {"description": null, "id": cat, "name": cat}, "default": {"enabled": on, "source": "x"}, "dependencies": deps, "description": format!("Enable {id}"), "id": id, "name": id});
        let catalog = json!({"result": [row("AHRS_EXT", "AHRS", false, json!([])), row("AHRS_EXT_VN", "AHRS", false, json!(["AHRS_EXT"])), row("GPS_UBLOX", "GPS", true, json!([]))]});
        let args = json!({"resource": "features", "board_id": "CubeOrange"});
        let all = catalog_brief(&args, catalog.clone());
        assert_eq!(all["categories"], json!({"AHRS": ["AHRS_EXT", "AHRS_EXT_VN"], "GPS": ["GPS_UBLOX"]}));
        assert_eq!(all["default_on"], json!(["GPS_UBLOX"]));
        assert_eq!(all["count"], 3);
        let one = catalog_brief(&json!({"resource": "features", "category": "ahrs"}), catalog);
        assert_eq!(one["features"], json!([
            {"id": "AHRS_EXT", "description": "Enable AHRS_EXT", "default_on": false},
            {"id": "AHRS_EXT_VN", "description": "Enable AHRS_EXT_VN", "default_on": false, "needs": ["AHRS_EXT"]},
        ]));
    }

    #[test]
    fn the_downloaded_log_list_keeps_what_the_id_does_not_say() {
        let listed = json!({"source": "downloaded", "note": "long", "logs": [
            {"id": "imported/aa_20261202123701_499.bin", "bytes": 10, "source": "downloaded", "onboard_id": 499, "saved_at": "2026-12-04T19:17:02Z", "flight_utc": "2026-12-02T12:37:01Z", "board": null, "sha256_16": "aa", "flight_stamp": "20261202123701", "vehicle": "imported"},
            {"id": "B1/bb_20261115162926_2.bin", "bytes": 20, "source": "downloaded", "onboard_id": 2, "saved_at": "2026-11-15T16:29:26Z", "flight_utc": null, "board": "DAKEFPVH743", "sha256_16": "bb", "vehicle": "B1"},
            {"id": "cloud:cc", "bytes": 30, "source": "cloud", "onboard_id": 3, "saved_at": "2026-11-01T00:00:00Z", "flight_utc": null, "board": null, "vehicle": "B2", "original_name": "00000003.BIN"},
        ]});
        let out = list_logs_brief(listed.clone(), &json!({"limit": 2}));
        assert_eq!(out["count"], 3);
        assert_eq!(out["logs"], json!([
            {"id": "imported/aa_20261202123701_499.bin", "bytes": 10, "saved_at": "2026-12-04T19:17:02Z", "flight_utc": "2026-12-02T12:37:01Z"},
            {"id": "B1/bb_20261115162926_2.bin", "bytes": 20, "saved_at": "2026-11-15T16:29:26Z", "board": "DAKEFPVH743"},
        ]));
        assert!(!out["note"].as_str().unwrap().contains("cloud:"), "the cloud sentence comes only with a cloud row");
        let flown = list_logs_brief(json!({"logs": [{"id": "B1/dd.bin", "bytes": 5, "source": "downloaded", "armed_s": 127.0, "params_changed": 3, "flight_before": "B1/cc.bin", "note": "new props"}]}), &json!({}));
        assert_eq!(flown["logs"][0], json!({"id": "B1/dd.bin", "bytes": 5, "armed_s": 127.0, "params_changed": 3, "flight_before": "B1/cc.bin", "note": "new props"}));
        let cloud = list_logs_brief(listed, &json!({"query": "dakef"}));
        assert_eq!(cloud["count"], 1);
        let cloud = list_logs_brief(json!({"logs": [{"id": "cloud:cc", "bytes": 30, "source": "cloud", "vehicle": "B2", "flight_utc": null}]}), &json!({}));
        assert_eq!(cloud["logs"][0], json!({"id": "cloud:cc", "bytes": 30, "source": "cloud", "vehicle": "B2"}));
        assert!(cloud["note"].as_str().unwrap().contains("cloud:"));
    }

    #[test]
    fn tool_arguments_go_back_as_objects() {
        assert_eq!(tool_args(json!("{\"limit\":10}")), json!({"limit": 10}));
        assert_eq!(tool_args(json!("{\"limit\":1")), json!({}));
        assert_eq!(tool_args(json!("")), json!({}));
        assert_eq!(tool_args(json!([1])), json!({}));
        assert_eq!(tool_args(Value::Null), json!({}));
        assert_eq!(
            tool_args(json!({"\"cat\"": ["a.lua"], "\"changes\"": [{"\"name\"": "SCR_ENABLE", "value": 1}]})),
            json!({"cat": ["a.lua"], "changes": [{"name": "SCR_ENABLE", "value": 1}]}),
            "quotes inside a key are dropped at every level"
        );
        let chunk = |args: &str| genai::chat::ToolCall {
            call_id: "toolu_1".into(),
            fn_name: "recent_status".into(),
            fn_arguments: json!(args),
            thought_signatures: None,
        };
        let mut calls = Vec::new();
        keep_call_chunk(&mut calls, chunk("{\"li"));
        keep_call_chunk(&mut calls, chunk("{\"limit\":10}"));
        assert_eq!(calls.len(), 1);
        let message = settled_message(assistant_from_calls(calls));
        let sent = message.content.tool_calls();
        assert_eq!(sent[0].fn_arguments, json!({"limit": 10}));
    }

    #[test]
    fn gemini_text_tool_calls_are_not_shown() {
        let (clean, calls) = take_leaked_calls("tool:default_api:recent_status{limit:10}");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].fn_name, "recent_status");
        assert_eq!(calls[0].fn_arguments["limit"], 10);
        assert!(clean.is_empty());
        assert!(shown_reply("tool:default_api:recent_status{limit:10}").is_empty());
        assert!(shown_reply("The vehicle is disarmed.").contains("disarmed"));
        let (clean, calls) = take_leaked_calls("Done.\n\ncall:default_api:suggest_next{items:[{kind:ask,label:Next,prompt:What next?}]}");
        assert_eq!(calls.len(), 1, "the `call:` spelling is a call too");
        assert_eq!(calls[0].fn_name, "suggest_next");
        assert_eq!(clean, "Done.");
        assert!(!shown_reply("Done.\ncall:default_api:sugg").contains("call:"), "a call still streaming is hidden");
    }

    #[test]
    fn a_simulator_refusal_while_the_ekf_settles_is_warming_up() {
        assert!(arm_warming_up(&["Arm: AHRS: waiting for home".to_string()]));
        assert!(arm_warming_up(&["PreArm: EKF3 still initialising".to_string()]));
        assert!(!arm_warming_up(&["PreArm: Throttle too high".to_string()]));
        assert!(!arm_warming_up(&[]));
    }

    #[test]
    fn a_code_block_in_the_reply_keeps_its_fences() {
        let text = "Script:

```python
print(1)
```
Done.";
        let (clean, calls) = take_leaked_calls(text);
        assert!(calls.is_empty());
        assert_eq!(clean, text);
        let (clean, calls) = take_leaked_calls("Checking.
```tool_code
print(default_api.recent_status(limit=10))
```");
        assert_eq!(calls.len(), 1);
        assert_eq!(clean, "Checking.");
    }

    #[test]
    fn save_document_is_not_a_client_tool() {
        let tools = tool_schema();
        let list = tools.as_array().expect("schema");
        assert!(!list.iter().any(|tool| tool["name"] == "save_document"));
        // The web search is the cloud's too: a chat on the user's own key does not have it.
        assert!(!list.iter().any(|tool| tool["name"] == "web_search"));
        let tools_list = chat_tools(&tool_schema());
        assert!(!tools_list.iter().any(|tool| tool.name.to_string() == "save_document"));
    }

    #[test]
    fn spread_stays_a_ratio_in_the_tool_description() {
        let tools = tool_schema();
        let list = tools.as_array().expect("schema");
        let desc = list.iter()
            .find(|tool| tool["name"] == "log_compute")
            .and_then(|tool| tool["description"].as_str())
            .expect("log_compute");
        assert!(desc.contains("how actual followed the command"));
        assert!(desc.contains("`step`, when one command held, returns `zeta`, `wn_hz`, and `fit_rms`."));
        assert!(desc.contains("`spectrogram`"));
        assert!(desc.contains("`coherence`"));
        assert!(desc.contains("`error_peak_share`"));
        assert!(desc.contains("`follows_throttle`"));
        assert!(desc.contains("`error_rms`"));
        assert!(desc.contains("Rise time, percent overshoot, and settling time are not separate fields."));
        assert!(desc.contains("`holds` lists each command that changed and then stayed"));
        assert!(desc.contains("`sides` returns `beyond` and `short`."));
        assert!(!desc.contains("An `error_peak_share` near 1 is one tone in the error."));
        assert!(!desc.contains("`coherence` is actual against the command"));
        assert!(!desc.contains("`error_rms` is the tracking reading."));
        assert!(!desc.contains("not a ranking of loops"));
        assert!(!desc.contains("not a delay of the controller"));
        assert!(!desc.contains("A null `mean` means that side had no samples."));
        assert!(!desc.contains("A null `sides` means those samples were not there"));
        assert!(!desc.contains("The entries are not an average."));
        assert!(super::skill_doc("logs").unwrap().body.contains("not a ranking of loops"));
        assert!(super::skill_doc("logs").unwrap().body.contains("It does not say the controller delayed by that time."));
        assert!(super::skill_doc("logs").unwrap().body.contains("The entries are not an average."));
        assert!(super::skill_doc("logs").unwrap().body.contains("A null `mean` means that side had no samples."));
        assert!(!desc.contains("The result note reads"), "{desc}");
        assert!(!desc.contains("The sentence reports that ratio. It is not a percent."), "{desc}");
        assert!(!desc.contains("not a frequency, not an overshoot, not damping, and not a gain."));
        assert!(!desc.contains("percent past the command"), "{desc}");
        assert!(!desc.contains("varied more than the command"), "{desc}");
    }

    #[test]
    fn logging_names_rejected_writes_without_a_cause() {
        let tools = tool_schema();
        let list = tools.as_array().expect("schema");
        let desc = list.iter()
            .find(|tool| tool["name"] == "log_inspect")
            .and_then(|tool| tool["description"].as_str())
            .expect("log_inspect");
        assert!(desc.contains("logging quality"));
        fn arguments_say_what_to_write(path: &str, value: &serde_json::Value) {
            let Some(props) = value.get("properties").and_then(|item| item.as_object()) else { return };
            for (key, spec) in props {
                let text = spec.get("description").and_then(|item| item.as_str()).unwrap_or("");
                assert!(!text.trim().is_empty(), "{path}.{key} does not say what to write");
                arguments_say_what_to_write(&format!("{path}.{key}"), spec);
                if let Some(items) = spec.get("items") {
                    arguments_say_what_to_write(&format!("{path}.{key}[]"), items);
                }
            }
        }
        for tool in list {
            arguments_say_what_to_write(tool["name"].as_str().unwrap_or("tool"), &tool["parameters"]);
        }
        let listed = list.iter().find(|tool| tool["name"] == "list_params").unwrap();
        let prefix = listed["parameters"]["properties"]["prefix"]["description"].as_str().unwrap();
        let glob = listed["parameters"]["properties"]["glob"]["description"].as_str().unwrap();
        assert!(prefix.contains("`ATC_RAT_`"), "{prefix}");
        assert!(prefix.contains("not used when `glob` is set"), "{prefix}");
        assert!(glob.contains("`ATC_*`"), "{glob}");
        assert!(glob.contains("`*RAT*`"), "{glob}");
        let doc = list.iter().find(|tool| tool["name"] == "param_doc").unwrap();
        let names = &doc["parameters"]["properties"]["names"];
        assert!(doc["parameters"]["properties"].get("name").is_none());
        assert!(names["description"].as_str().unwrap().contains("or a list of them"));
        assert_eq!(super::param_names(&json!({"names": "ATC_RAT_RLL_P"})), vec!["ATC_RAT_RLL_P".to_string()]);
        assert_eq!(super::param_names(&json!({"names": ["ATC_RAT_RLL_P", " ATC_RAT_PIT_P "]})), vec!["ATC_RAT_RLL_P".to_string(), "ATC_RAT_PIT_P".to_string()]);
        assert!(desc.contains("write-buffer picture"));
        assert!(!desc.contains("The result note reads"), "{desc}");
        assert!(!desc.contains("It does not name which message was rejected."));
        assert!(!desc.contains("It does not say the storage failed."));
        assert!(!desc.contains("that is not a count of zero."));
        assert!(!desc.contains("means the file ended inside a message"));
        assert!(!desc.contains("LOG_FILE_BUFSIZE"), "{desc}");
        for tool in list {
            let text = tool["description"].as_str().unwrap_or("");
            assert!(!text.contains("The result note reads"), "{}", tool["name"]);
        }
    }

    #[test]
    fn a_text_tool_result_stays_unquoted() {
        let raw = "<file>\npath: a.cpp\n<text>\nline {\"a\": true}\n</text>\n</file>\n";
        assert_eq!(tool_text(&serde_json::Value::String(raw.into()), &mut Default::default()), raw);
        assert_eq!(tool_text(&json!({"ok": true}), &mut Default::default()), "ok: true");
        let tools = tool_schema();
        let desc = tools.as_array().unwrap().iter()
            .find(|tool| tool["name"] == "source_browser")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(desc.contains("its `text` is the file text."));
        assert!(desc.contains("An error has an `error` line and no text."));
    }

    #[test]
    fn a_turn_keeps_five_charts_and_the_model_does_not_receive_samples() {
        let mut book = ChartBook::default();
        let draw = json!({ "file": "a", "axes": [] });
        for _ in 0..5 {
            assert!(matches!(admit_chart(&mut book, &draw).unwrap(), ChartSlot::Keep));
        }
        assert!(matches!(admit_chart(&mut book, &draw).unwrap(), ChartSlot::Full));
        assert_eq!(book.n, 5);
        let mut body = json!({
            "ok": true,
            "chart": { "axes": [ { "lines": [ { "name": "actual", "x": [0.0, 1.0], "y": [2.0, 3.0] } ] } ] }
        });
        let shown = tool_text(&body, &mut Default::default());
        assert!(shown.contains("points: 2") && !shown.contains(" x: "), "{shown}");
        let mut brief = body.clone();
        scrub_chart(&mut brief);
        let line = &brief["chart"]["axes"][0]["lines"][0];
        assert_eq!(line["points"], json!(2));
        assert_eq!(line["y_min"], json!(2.0));
        assert_eq!(line["y_max"], json!(3.0));
        assert_eq!(line["x_min"], json!(0.0));
        assert_eq!(line["x_max"], json!(1.0));
        let rows = vec![
            msg(1, "user", "draw"),
            msg(2, "tool", &json!({ "name": "show_chart", "output": body }).to_string()),
        ];
        let kept = plan_context(&rows).recent.into_iter().find(|(role, _)| role == "tool").expect("tool").1;
        assert!(!kept.contains(" x: ") && !kept.contains("\"x\""), "{kept}");
        assert!(kept.contains("y_min"), "{kept}");
        scrub_chart(&mut body);
        assert!(body["chart"]["axes"][0]["lines"][0].get("x").is_none());
        let schema = tool_schema();
        let desc = schema.as_array().unwrap().iter()
            .find(|tool| tool["name"] == "show_chart")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(desc.contains("At most 5 charts are shown in one turn."));
        assert!(desc.contains("A later call with the same `slug` replaces that chart."));
        assert!(desc.contains("`remove: true` with that slug removes the chart."));
        assert!(desc.contains("It does not include the samples."));
    }

    #[test]
    fn a_slug_replaces_or_removes_a_chart_without_adding_one() {
        let mut book = ChartBook::default();
        let pitch = json!({ "file": "a", "slug": " pitch ", "axes": [] });
        let revised = json!({ "file": "a", "slug": "pitch", "title": "revised", "axes": [] });
        assert!(matches!(admit_chart(&mut book, &pitch).unwrap(), ChartSlot::Keep));
        assert!(matches!(admit_chart(&mut book, &revised).unwrap(), ChartSlot::Keep));
        assert_eq!(book.n, 1);
        for i in 0..4 {
            let args = json!({ "file": "a", "slug": format!("s{i}"), "axes": [] });
            assert!(matches!(admit_chart(&mut book, &args).unwrap(), ChartSlot::Keep));
        }
        assert_eq!(book.n, 5);
        let extra = json!({ "file": "a", "slug": "extra", "axes": [] });
        assert!(matches!(admit_chart(&mut book, &extra).unwrap(), ChartSlot::Full));
        assert!(matches!(admit_chart(&mut book, &revised).unwrap(), ChartSlot::Keep));
        assert!(matches!(admit_chart(&mut book, &json!({ "slug": "pitch", "remove": true })).unwrap(), ChartSlot::Remove { known: true }));
        assert_eq!(book.n, 4);
        assert!(matches!(admit_chart(&mut book, &extra).unwrap(), ChartSlot::Keep));
        assert!(matches!(admit_chart(&mut book, &json!({ "slug": "missing", "remove": true })).unwrap(), ChartSlot::Remove { known: false }));
        assert_eq!(book.n, 5);
        assert!(admit_chart(&mut book, &json!({ "remove": true })).is_err());
    }

    #[test]
    fn show_live_keeps_one_view_and_names_lines_it_can_draw() {
        let schema = tool_schema();
        let desc = schema.as_array().unwrap().iter()
            .find(|tool| tool["name"] == "show_live")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(desc.contains("At most 5 charts."));
        assert!(desc.contains("At most 8 lines on one chart."));
        assert!(desc.contains("A later call replaces this view."));
        assert!(desc.contains("It does not add a chart."));
        assert!(desc.contains("It does not include samples."));
        let mut sample = Sample::empty();
        sample.params.insert("ATC_ANG_RLL_P".into(), 4.5);
        let value = show_live(&json!({
            "charts": [
                { "title": "rate", "lines": ["ATTITUDE.rollspeed", "ATTITUDE.pitch", "ATC_ANG_RLL_P", "NOT_A_LINE_ZZ"] },
                { "lines": ["ATTITUDE.roll"] }
            ]
        }), &sample);
        assert_eq!(value["ok"], true);
        assert!(value.get("note").is_none());
        assert_eq!(value["charts"][0]["lines"][0]["id"], "ATTITUDE.rollspeed");
        assert_eq!(value["charts"][0]["lines"][2]["id"], "p:ATC_ANG_RLL_P");
        assert_eq!(value["charts"][0]["lines"][2]["kind"], "param");
        assert_eq!(value["charts"][1]["lines"][0]["id"], "ATTITUDE.roll");
        assert_eq!(value["charts"][1]["title"], "ATTITUDE.roll");
        let missing = value["missing"].as_array().unwrap();
        assert!(missing.iter().any(|v| v == "NOT_A_LINE_ZZ"));
        assert!(!value.to_string().contains("\"x\""));
        let mut live_on = false;
        let mut first = value.clone();
        stamp_live("show_live", &mut first, &mut live_on);
        assert_eq!(first["replaced"], false);
        let mut second = value.clone();
        stamp_live("show_live", &mut second, &mut live_on);
        assert_eq!(second["replaced"], true);
        assert!(second["note"].as_str().unwrap().contains("replaces the previous live view"));
        let mut charts = Vec::new();
        for i in 0..6 {
            charts.push(json!({ "title": format!("c{i}"), "lines": ["roll"] }));
        }
        assert_eq!(show_live(&json!({ "charts": charts }), &sample)["ok"], false);
        assert_eq!(show_live(&json!({
            "charts": [{ "lines": ["roll", "pitch", "yaw", "rate", "des", "p", "i", "d", "cmd"] }]
        }), &sample)["ok"], false);
        assert_eq!(show_live(&json!({ "charts": [] }), &sample)["ok"], false);
    }

    #[test]
    fn live_buffer_reads_the_window_and_names_a_gap() {
        let schema = tool_schema();
        let tools = schema.as_array().unwrap();
        let desc = tools.iter()
            .find(|tool| tool["name"] == "live_buffer")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(desc.contains("at most 8"));
        assert!(desc.contains("It does not return every sample."));
        assert!(desc.contains("Recent numbers for live fields"));
        assert!(!desc.contains("The result note reads"));
        assert!(!desc.contains("An empty unit is unknown."));
        assert!(desc.contains("live_fields"));
        assert!(!desc.contains("A parameter is `get_param`"));
        assert!(SKILL_ROOT.contains("The value is `get_param`."));
        let state = tools.iter()
            .find(|tool| tool["name"] == "vehicle_state")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(state.contains("Whether the link is up"));
        assert!(state.contains("vehicle_comment"));
        let comment_tool = tools.iter()
            .find(|tool| tool["name"] == "vehicle_comment")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(comment_tool.contains("stops the turn"));
        assert!(!tools.iter().any(|tool| tool["name"] == "firmware_comment"));
        assert!(!state.contains("`linked: false`"));
        assert!(state.contains('\n'));
        assert!(!desc.contains("rng_m"));
        let fields_desc = tools.iter()
            .find(|tool| tool["name"] == "live_fields")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(fields_desc.contains("MESSAGE.field"));
        assert!(!fields_desc.contains("The result note reads"));
        assert!(!fields_desc.contains("An empty unit is unknown."));
        assert!(!fields_desc.contains("list_params"));
        assert!(!fields_desc.contains("log_params"));
        assert!(!fields_desc.contains("log_schema"));
        assert!(!fields_desc.contains("A live field is not a parameter."));
        assert!(SKILL_ROOT.contains("A live field is not a parameter."));
        assert!(SKILL_ROOT.contains("The value is `log_params`."));
        assert!(SKILL_ROOT.contains("The names come from `log_schema`"));
        let catalog = live_fields(&json!({}));
        assert_eq!(catalog["ok"], true);
        assert!(catalog["fields"].is_object());
        assert!(fields_desc.contains("`fields` is an object:"));
        assert!(!fields_desc.contains("`l`"));
        assert!(!fields_desc.contains("`u`"));
        assert!(!fields_desc.contains("only_present"));
        let note = catalog["note"].as_str().unwrap();
        assert!(note.contains("The key is the message"));
        assert!(note.contains("MAVLink unit"));
        let gap = live_buffer(&json!({ "line": "NOT_A_LINE" }));
        assert!(gap["note"].as_str().unwrap().contains("MAVLink definition's unit"));
        assert!(gap["note"].as_str().unwrap().contains("`missing`: this is not a live field."));
        let live = tools.iter()
            .find(|tool| tool["name"] == "show_live")
            .and_then(|tool| tool["description"].as_str())
            .unwrap();
        assert!(live.contains("live_fields"));
        assert!(!live.contains("rng_m"));
        assert!(SKILL_ROOT.contains("live_fields"));
        assert!(SKILL_ROOT.contains("logged parameter"));
        assert!(SKILL_ROOT.contains("log field"));
        assert!(!SKILL_ROOT.contains("rng_m"));
        assert!(!SKILL_ROOT.contains("sonarrange"));
        assert!(SKILL_ROOT.contains("live_buffer"));
        assert!(SKILL_ROOT.contains("https://github.com/ArduLoops/ArduLoops/issues"));
        assert!(SKILL_ROOT.contains("## This station"));
        assert!(SKILL_ROOT.contains("It is reported when the user asked for it, the request makes sense for this station, and nothing here does it."));
        assert!(SKILL_ROOT.contains("A part is a tool, a control on the screen, a drawing, or another action."));
        assert!(SKILL_ROOT.contains("When the user asked what is missing and no such part remains, the answer is that nothing needs to be added."));
        assert!(super::skill_doc("logs").unwrap().body.contains("The first sentence says how that loop behaved"));
        assert!(super::skill_doc("logs").unwrap().body.contains("Read one loop in this order."));
        assert!(super::skill_doc("logs").unwrap().body.contains("It does not say the controller delayed by that time."));
        assert!(super::skill_doc("logs").unwrap().body.contains("A large `d_share` is the D column following faster changes."));
        assert!(SKILL_ROOT.contains("A span is not a scale for an altitude error."));
        assert!(SKILL_ROOT.contains("`firmware_library` returns the same as `controller.profile` and `controller.comment`."));
        assert!(SKILL_ROOT.contains("one `suggest_next` question button asks for every missing detail of the airframe"));
        assert!(!SKILL_ROOT.contains("SIM_FRM_"));
        assert!(!SKILL_ROOT.contains("Ask for the span, the mass, and the propeller size"));
        assert!(super::skill_doc("logs").unwrap().body.contains("A transient is an entry of `holds`"));
        assert!(super::skill_doc("logs").unwrap().body.contains("`sides` splits the samples in `active_count` into `beyond` and `short`."));
        assert!(super::skill_doc("logs").unwrap().body.contains("The entries are not an average."));
        assert!(super::skill_doc("logs").unwrap().body.contains("When `sample_hz` is coarse beside that motion, the measurement does not support a gain change."));
        assert!(SKILL_ROOT.contains("Do not tell the user to open Mission Planner"));
        assert!(!SKILL_ROOT.contains("`present`"));
        assert!(!SKILL_ROOT.contains("`l` is a shorter"));
        assert_eq!(live_buffer(&json!({}))["ok"], false);
        assert_eq!(live_buffer(&json!({
            "lines": ["roll", "pitch", "yaw", "rate", "des", "p", "i", "d", "cmd"]
        }))["ok"], false);
        let drawn = show_live(&json!({
            "charts": [{ "lines": ["DISTANCE_SENSOR.current_distance", "OPTICAL_FLOW.quality"] }]
        }), &Sample::empty());
        assert_eq!(drawn["ok"], true);
        assert_eq!(drawn["charts"][0]["lines"][0]["id"], "DISTANCE_SENSOR.current_distance");
        assert_eq!(drawn["charts"][0]["lines"][1]["id"], "OPTICAL_FLOW.quality");
    }

    #[test]
    fn a_computation_is_kept_whole() {
        let mut results = Vec::new();
        for i in 0..6 {
            results.push(json!({
                "op": "track",
                "error_rms": i,
                "holds": [{ "command": 10.0 + i as f64 }],
                "note": "n".repeat(60_000),
            }));
        }
        let full = json!({ "ok": true, "count": 6, "results": results });
        let kept = fit_result("log_compute", full.clone());
        assert!(kept.get("truncated").is_none(), "{kept}");
        assert_eq!(kept["results"][5]["holds"][0]["command"], json!(15.0), "{kept}");
        let cut = fit_result("source_browser", full.clone());
        assert_eq!(cut["truncated"], json!(true), "{cut}");
        let page = fit_result("ardupilot_doc", json!("<page>\ntitle: Page\n<text>\n# Page\n</text>\n</page>\n"));
        assert_eq!(page, json!("<page>\ntitle: Page\n<text>\n# Page\n</text>\n</page>\n"), "a text result stays text");
        let schema = fit_result("log_schema", full.clone());
        assert!(schema.get("truncated").is_none(), "{schema}");

        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE ai_message (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );",
        ).unwrap();
        note_tool(&c, "c", "log_compute", &json!({}), &full, 0.0);
        let body: String = c.query_row("SELECT body FROM ai_message WHERE role='tool'", [], |row| row.get(0)).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(saved["output"].get("preview").is_none(), "{saved}");
        assert_eq!(saved["output"]["results"][5]["error_rms"], json!(5), "{saved}");
    }

    #[test]
    fn a_stopped_turn_is_named_and_a_waiting_card_is_not() {
        assert_eq!(provider_failure("empty provider response"), "The model returned no text.");
        assert_eq!(provider_failure("ARDULOOPS_FIREBASE_API_KEY is not set."), "Sign in required.");
        assert_eq!(provider_failure("429 Too many tools in this request."), "paused_limit");
        assert_eq!(provider_failure("429 This request reached its cost limit."), "paused_limit");
        assert_eq!(provider_failure("429 The AI budget for this period is used up."), "The AI budget for this period is used up.");
        assert_eq!(provider_failure("429 Daily quota exceeded."), "quota exceeded");
        assert_eq!(failure_body("ARDULOOPS_FIREBASE_API_KEY is not set.", "Sign in required."), "Sign in required.");
        assert_eq!(
            provider_failure("400 the input token count exceeds the maximum number of input tokens"),
            "The model rejected this turn because the request was too long.",
        );
        let body = failure_body(
            "400 the input token count exceeds the maximum number of input tokens",
            "The model rejected this turn because the request was too long.",
        );
        assert!(body.contains("token count"), "{body}");
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE ai_chat (id TEXT PRIMARY KEY, title TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE ai_message (id INTEGER PRIMARY KEY AUTOINCREMENT, chat_id TEXT NOT NULL, role TEXT NOT NULL, body TEXT NOT NULL, created_at INTEGER NOT NULL);
             CREATE TABLE ai_proposal (id TEXT PRIMARY KEY, chat_id TEXT NOT NULL, status TEXT NOT NULL, param TEXT NOT NULL, old_value REAL, new_value REAL NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL);",
        ).unwrap();
        c.execute("INSERT INTO ai_chat (id, title, created_at, updated_at) VALUES ('open', 't', 1, 1)", []).unwrap();
        c.execute("INSERT INTO ai_chat (id, title, created_at, updated_at) VALUES ('card', 't', 1, 1)", []).unwrap();
        c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES ('open', 'tool', '{}', 1)", []).unwrap();
        c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES ('card', 'tool', '{}', 1)", []).unwrap();
        c.execute("INSERT INTO ai_proposal (id, chat_id, status, param, old_value, new_value, reason, created_at) VALUES ('p', 'card', 'pending', 'Connect', NULL, 0, '', 1)", []).unwrap();
        note_stopped_turns_on(&c);
        let open: String = c.query_row("SELECT body FROM ai_message WHERE chat_id='open' AND role='assistant'", [], |row| row.get(0)).unwrap();
        assert_eq!(open, "This turn stopped before a reply.");
        let card: i64 = c.query_row("SELECT COUNT(*) FROM ai_message WHERE chat_id='card' AND role='assistant'", [], |row| row.get(0)).unwrap();
        assert_eq!(card, 0);
    }

    #[test]
    fn an_archived_chat_keeps_its_content_and_a_deleted_one_leaves_nothing() {
        let c = Connection::open_in_memory().unwrap();
        crate::migrate::apply(&c).unwrap();
        for id in ["keep", "gone"] {
            c.execute("INSERT INTO ai_chat (id, title, created_at, updated_at) VALUES (?1, 't', 1, 1)", [id]).unwrap();
            c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES (?1, 'user', 'hi', 1)", [id]).unwrap();
            c.execute("INSERT INTO ai_proposal (id, chat_id, status, param, new_value, reason, created_at) VALUES (?1, ?1, 'pending', 'X', 0, '', 1)", [id]).unwrap();
        }
        let count = |table: &str, id: &str| -> i64 {
            c.query_row(&format!("SELECT count(*) FROM {table} WHERE chat_id=?1"), [id], |row| row.get(0)).unwrap()
        };
        archive_chats(&c, &json!({"ids": ["keep"]})).unwrap();
        let listed = list_chats(&c);
        let archived: Vec<_> = listed["chats"].as_array().unwrap().iter().map(|chat| (chat["id"].as_str().unwrap(), chat["archived"].as_bool().unwrap())).collect();
        assert_eq!(archived, [("gone", false), ("keep", true)], "archived chats come last");
        assert_eq!((count("ai_message", "keep"), count("ai_proposal", "keep")), (1, 1));

        delete_chats(&c, &json!({"ids": ["gone"]})).unwrap();
        assert_eq!((count("ai_message", "gone"), count("ai_proposal", "gone")), (0, 0));
        assert_eq!((count("ai_message", "keep"), count("ai_proposal", "keep")), (1, 1), "another chat is not touched");
        assert_eq!(list_chats(&c)["chats"].as_array().unwrap().len(), 1);

        archive_chats(&c, &json!({"ids": ["keep"], "archived": false})).unwrap();
        assert_eq!(list_chats(&c)["chats"][0]["archived"], json!(false));
        assert!(delete_chats(&c, &json!({"ids": []})).is_err());
    }

    #[test]
    fn a_chat_with_a_running_turn_is_not_deleted() {
        let c = Connection::open_in_memory().unwrap();
        crate::migrate::apply(&c).unwrap();
        c.execute("INSERT INTO ai_chat (id, title, created_at, updated_at) VALUES ('busy-chat', 't', 1, 1)", []).unwrap();
        let gen = begin_live("busy-chat");
        let answer = delete_chats(&c, &json!({"ids": ["busy-chat"]})).unwrap();
        end_live(gen);
        assert_eq!(answer["busy"], json!(["busy-chat"]));
        // An approved flash runs without a turn of its own.
        c.execute("INSERT INTO ai_proposal (id, chat_id, status, param, new_value, reason, created_at, kind) VALUES ('f', 'busy-chat', 'waiting', 'Flash firmware', 0, '', 1, 'flash')", []).unwrap();
        assert_eq!(archive_chats(&c, &json!({"ids": ["busy-chat"]})).unwrap()["busy"], json!(["busy-chat"]));
        assert_eq!(list_chats(&c)["chats"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_note_sent_during_the_reply_becomes_the_next_message() {
        let c = Connection::open_in_memory().unwrap();
        crate::migrate::apply(&c).unwrap();
        for (role, body) in [("user", "first"), ("quote", "its quote"), ("steer", "note"), ("view", "its view"), ("assistant", "reply")] {
            c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES ('late', ?1, ?2, 1)", [role, body]).unwrap();
        }
        assert!(late_steers_to_turn(&c, "late"));
        let mut st = c.prepare("SELECT role, body FROM ai_message WHERE chat_id='late' ORDER BY id").unwrap();
        let rows: Vec<(String, String)> = st.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().flatten().collect();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(role, body)| (role.as_str(), body.as_str())).collect();
        assert_eq!(rows, [("user", "first"), ("quote", "its quote"), ("assistant", "reply"), ("user", "note"), ("view", "its view")]);
        assert!(!late_steers_to_turn(&c, "late"), "nothing is left to answer");
    }

    #[test]
    fn a_steer_becomes_a_user_message_when_the_turn_takes_it() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE ai_message (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );",
        ).unwrap();
        c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES ('c', 'steer', 'waiting', 1)", []).unwrap();
        c.execute("INSERT INTO ai_message (chat_id, role, body, created_at) VALUES ('c', 'steer', 'during', 2)", []).unwrap();
        claim_steers_through(&c, "c", 1);
        let waiting: String = c.query_row("SELECT role FROM ai_message WHERE body='waiting'", [], |row| row.get(0)).unwrap();
        let during: String = c.query_row("SELECT role FROM ai_message WHERE body='during'", [], |row| row.get(0)).unwrap();
        assert_eq!(waiting, "user");
        assert_eq!(during, "steer");
        let mut after = 1i64;
        let note = drain_steers(&c, "c", &mut after).unwrap();
        assert_eq!(note, "during");
        assert_eq!(after, 2);
        let during: String = c.query_row("SELECT role FROM ai_message WHERE body='during'", [], |row| row.get(0)).unwrap();
        assert_eq!(during, "user");
    }

    #[test]
    fn a_stopped_turn_releases_the_next_message() {
        let first = begin_live("stopped-chat");
        assert!(turn_is_live("stopped-chat"));
        let other = begin_live("other-chat");
        halt_turn("stopped-chat");
        assert!(!gen_halted(other), "stopping one chat leaves the other running");
        end_live(other);
        adopt_live(first);
        assert!(turn_is_live("stopped-chat"));
        assert!(turn_halted());
        end_live(first);
        assert!(!turn_is_live("stopped-chat"));
        let second = begin_live("stopped-chat");
        assert_ne!(first, second);
        assert!(turn_is_live("stopped-chat"));
        assert!(!turn_halted());
        end_live(second);
        assert!(!turn_is_live("stopped-chat"));
    }

    #[test]
    fn a_param_audit_detail_is_json() {
        let text = change_detail(Some(0.00800000037997961), 0.006, "batch-1");
        assert!(!text.contains("Some("));
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert!((value["old"].as_f64().unwrap() - 0.008).abs() < 1e-9);
        assert!((value["requested"].as_f64().unwrap() - 0.006).abs() < 1e-9);
        assert_eq!(value["batch"], "batch-1");
        let plain = change_detail(None, 1.2, "");
        assert!(plain.contains("\"old\":null"));
        assert!(!plain.contains("batch"));
        assert_eq!(batch_token(&json!({"batch": "batch-1"})), "batch-1");
        assert!(batch_token(&json!({"batch": "bad id"})).is_empty());
    }

    #[test]
    fn a_ui_note_keeps_a_settled_change() {
        let notes = ui_notes(&json!({
            "changes": [
                {"kind": "param", "name": "ATC_RAT_RLL_P", "from": 0.135, "value": 0.135},
                {"kind": "param", "name": "ATC_RAT_RLL_P", "from": 0.135, "value": 0.2},
                {"kind": "param", "name": "ATC_RAT_PIT_P", "from": 0.135, "value": 0.2}
            ]
        })).expect("notes");
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].0, "param ATC_RAT_RLL_P");
        assert!(notes[0].1.is_empty());
        let detail: serde_json::Value = serde_json::from_str(&notes[0].2).expect("json");
        assert_eq!(detail["batch"], serde_json::from_str::<serde_json::Value>(&notes[1].2).unwrap()["batch"]);
        let mode = ui_notes(&json!({"changes": [{"kind": "mode", "from": "ALT_HOLD", "mode": "LOITER"}]})).unwrap();
        assert_eq!(mode, vec![("mode".into(), "ALT_HOLD → LOITER".into(), String::new())]);
        let arm = ui_notes(&json!({"changes": [{"kind": "arm", "on": false}]})).unwrap();
        assert_eq!(arm[0].0, "disarm");
        assert_eq!(arm[0].1, "disarmed");
        assert!(ui_notes(&json!({"changes": [{"kind": "stick"}]})).is_err());
    }

    #[test]
    fn a_fresh_link_needs_a_recent_heartbeat() {
        let now = 1_000.0;
        assert!(link_fresh(&json!({"ok": true, "heartbeat_at": 998.0}), now));
        assert!(!link_fresh(&json!({"ok": true, "heartbeat_at": 990.0}), now));
        assert!(!link_fresh(&json!({"ok": false, "heartbeat_at": 999.0}), now));
    }

    #[test]
    fn an_open_link_is_not_opened_again() {
        let now = 1_000.0;
        let state = json!({"ok": true, "heartbeat_at": 999.0, "detail": "serial:COM11:115200"});
        assert!(connect_already_up(&state, "serial:COM11:115200", now));
        assert!(connect_already_up(&state, "serial:com11:115200", now));
        assert!(!connect_already_up(&state, "serial:COM12:115200", now));
        assert!(!connect_already_up(&json!({"ok": true, "heartbeat_at": 990.0, "detail": "serial:COM11:115200"}), "serial:COM11:115200", now));
    }

    #[test]
    fn an_applied_connect_keeps_the_link_snapshot() {
        let item = outcome_item(
            "applied",
            "Connect",
            None,
            0.0,
            r#"{"linked":true,"detail":"serial:COM11:115200","already_linked":true,"note":"left as it was"}"#,
        );
        assert_eq!(item["linked"], json!(true));
        assert_eq!(item["detail"], json!("serial:COM11:115200"));
        assert_eq!(item["already_linked"], json!(true));
        assert!(item["note"].as_str().unwrap_or("").contains("left as it was"));
    }

    #[test]
    fn the_note_keeps_every_heading() {
        let prompt = compact_prompt("<previous_note>\n(none)\n</previous_note>");
        for heading in ["Constraints:", "Decisions:", "Findings:", "Vehicle:", "Open:"] {
            assert!(prompt.contains(heading), "{heading}");
        }
        assert!(prompt.contains("write none"));
        assert!(prompt.contains("the turn replaces the note"));
        assert!(prompt.contains("8000 characters"));
    }

    #[test]
    fn an_attached_log_is_named_as_the_file_argument() {
        let note = attached_log_note("002F/094d906674953735_20260929211739_3.bin", false);
        assert!(note.contains("file is 002F/094d906674953735_20260929211739_3.bin"));
        assert!(note.contains("may not repeat"));
        let prompt = conversation_prompt("user: look at the rate loop", "002F/094d906674953735_20260929211739_3.bin", false);
        assert!(prompt.contains("<attached_log>"));
        assert!(prompt.contains("file is 002F/094d906674953735_20260929211739_3.bin"));
        assert_eq!(attached_log_note("", false), "");
        assert!(!conversation_prompt("user: hi", "", false).contains("attached_log"));
        let later = attached_log_note("002F/094d906674953735_20260929211739_3.bin", true);
        assert!(later.contains("earlier in this chat"), "{later}");
        assert!(later.contains("file is 002F/094d906674953735_20260929211739_3.bin"), "{later}");
        assert!(super::for_context("attach", "002F/x.bin").contains("attached local log 002F/x.bin"));
        let body = json!({ "name": "skill_load", "input": { "names": ["logs"] }, "output": format!("<skill name=\"logs\" state=\"loaded\">\n{}\n</skill>", super::skill_doc("logs").unwrap().body.trim_end()) }).to_string();
        assert_eq!(
            super::for_context("tool", &body),
            "skill_load {\"names\":[\"logs\"]}\n<skill name=\"logs\" state=\"loaded, text in the instructions\"></skill>",
            "the history keeps the line, the skill text is in the system prompt"
        );
    }

    #[test]
    fn suggestions_keep_the_first_four_complete_items() {
        let out = super::suggestions(&json!({
            "items": [
                { "kind": "ask", "label": " Why? ", "prompt": "Why did the nose drop?" },
                { "kind": "ask", "label": "", "prompt": "no label" },
                { "kind": "offer", "label": "Report", "prompt": "Build an interactive HTML report." },
                { "kind": "ask", "label": "GPS", "prompt": "What did GPS do?" },
                { "kind": "ask", "label": "Third", "prompt": "Third question" },
                { "kind": "other", "label": "X", "prompt": "Y" }
            ]
        }));
        assert_eq!(out["ok"], true);
        assert_eq!(out["ask"].as_array().unwrap().len(), 3);
        assert_eq!(out["ask"][0]["label"], "Why?");
        assert_eq!(out["ask"][1]["label"], "GPS");
        assert_eq!(out["ask"][2]["label"], "Third");
        assert_eq!(out["offer"][0]["prompt"], "Build an interactive HTML report.");
        assert_eq!(super::suggestions(&json!({}))["ok"], false);
        assert!(tool_schema().as_array().unwrap().iter().any(|tool| tool["name"] == "suggest_next"));
    }

    #[test]
    fn attached_images_go_with_the_user_message() {
        assert!(store_image(b"", "image/png").is_err());
        assert!(store_image(b"text", "text/plain").is_err());
        let id = store_image(b"\x89PNG test bytes for the image store", "image/png").unwrap();
        assert!(id.ends_with(".png") && id.len() == 20, "{id}");
        assert_eq!(store_image(b"\x89PNG test bytes for the image store", "image/png").unwrap(), id);
        assert_eq!(image_file(&id).unwrap().1, "image/png");
        assert!(image_file("../secret.png").is_none());
        assert!(image_file("0123456789abcdef.exe").is_none());
        let ids = image_ids(&json!([id, id, "nope.png", 7]));
        assert_eq!(ids, vec![id.clone()]);
        let images = turn_images(&json!([id]));
        assert_eq!(images.len(), 1);
        let message = user_message("look at this", images);
        assert_eq!(message.content.texts(), vec!["look at this"]);
        assert_eq!(message.content.binaries().len(), 1);
        let wire = super::wire_message(&message);
        assert_eq!(wire["images"][0]["media_type"], "image/png");
        assert!(!wire["images"][0]["data"].as_str().unwrap().is_empty());
        assert!(super::for_context("image", &id).contains("attached an image"));
        assert_eq!(user_message("plain", Vec::new()).content.binaries().len(), 0);
        let _ = std::fs::remove_file(crate::db::data_dir().join("ai-images").join(&id));
    }

    #[test]
    fn an_attached_log_names_its_board_beside_the_vehicle() {
        let log = "002F00354D53501220303932/0123456789abcdef_00000045.bin";
        let same = attached_log_board_note(log, Some(("the linked vehicle", "002F0035 4D535012 20303932")));
        assert!(same.contains("the same board"), "{same}");
        assert!(!same.contains("log_params"), "{same}");
        let other = attached_log_board_note(log, Some(("the saved parameter set", "1A2B0035")));
        assert!(other.contains("a different board"), "{other}");
        assert!(other.contains("not the board that recorded this log"), "{other}");
        assert!(other.contains("log_params of this file"), "{other}");
        let bare = attached_log_board_note("imported/0123456789abcdef_flight.bin", Some(("the linked vehicle", "1A2B")));
        assert!(bare.contains("carries no board uid"), "{bare}");
        let unknown = attached_log_board_note(log, Some(("the linked vehicle", "")));
        assert!(unknown.contains("is unknown"), "{unknown}");
        assert_eq!(attached_log_board_note(log, None), "");
    }

    #[test]
    fn a_provider_error_shows_what_the_provider_said() {
        let err = "Web stream error for model 'claude-opus-5-5 (adapter: Anthropic)'.\nCause: HTTP error.\nStatus: 400 Bad Request Bad Request\nBody: {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits.\"},\"request_id\":\"req_011\"}";
        let kind = provider_failure(err);
        assert_eq!(kind, "The provider account has no credit.");
        let body = failure_body(err, kind);
        let mut lines = body.lines();
        assert_eq!(lines.next(), Some("The provider account has no credit."));
        assert_eq!(
            lines.next(),
            Some("Anthropic: Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits. (HTTP 400)"),
        );
        assert!(body.contains("req_011"), "{body}");
        let limit = "Your API key has reached its configured spend limit. Update your limit at https://platform.openai.com/goto/api-keys/key_x.";
        assert_eq!(provider_failure(limit), "The provider account has no credit.");
        let odd = "Web stream error for model 'claude-opus-5-5 (adapter: Anthropic)'.\nCause: HTTP error.\nStatus: 400 Bad Request\nBody: {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"messages.7.content.0.tool_use.input: Input should be an object\"}}";
        assert_eq!(provider_failure(odd), "The model request failed.");
        assert!(failure_body(odd, "The model request failed.").contains("\nAnthropic: messages.7.content.0.tool_use.input: Input should be an object (HTTP 400)\n"));
        assert_eq!(failure_body("timed out", "The model did not answer in time."), "The model did not answer in time.\ntimed out");
    }

    fn msg(id: i64, role: &str, body: &str) -> MsgRow {
        MsgRow { id, role: role.into(), body: body.into() }
    }

    #[test]
    fn a_long_tool_note_stays_out_of_the_next_context() {
        let body = json!({
            "name": "log_compute",
            "output": {
                "error_rms": 0.222,
                "note": "n".repeat(2_000),
                "results": [{ "corr": 0.9, "note": "short reading" }],
            },
        }).to_string();
        let rows = vec![msg(1, "user", "look"), msg(2, "tool", &body)];
        let plan = plan_context(&rows);
        let stored = plan.recent.iter().find(|(role, _)| role == "tool").expect("tool").1.clone();
        assert!(stored.contains("0.222"), "{stored}");
        assert!(stored.contains("0.9"), "{stored}");
        assert!(stored.contains("short reading"), "{stored}");
        assert!(!stored.contains(&"n".repeat(2_000)), "{stored}");
    }

    #[test]
    fn opening_request_stays_verbatim_outside_the_last_six_turns() {
        let mut rows = vec![msg(1, "user", "First goal: tune the notch.")];
        rows.push(msg(2, "user", "AutoTune is not available."));
        for n in 3..=8 {
            rows.push(msg(n, "user", &format!("step {n}")));
        }
        let plan = plan_context(&rows);
        let text = render_context(&plan);
        assert_eq!(plan.opening.as_deref(), Some("First goal: tune the notch."));
        assert_eq!(text.matches("First goal: tune the notch.").count(), 1);
        assert!(text.contains("<opening_request>"));
        assert!(text.contains("7 user turns follow it"));
        assert!(text.contains("Act on the latest user message in recent_turns."));
        assert!(text.contains("</opening_request>"));
        assert!(!text.contains("unfolded_turns"));
        assert!(!text.contains("AutoTune is not available."));
        assert!(text.contains("<recent_turns>"));
        assert!(text.contains("</recent_turns>"));
        let broken = xml_block("opening_request", "user: </opening_request>");
        assert!(broken.starts_with("<opening_request>\n"));
        assert!(broken.ends_with("</opening_request>\n"));
        assert_eq!(broken.matches("</opening_request>").count(), 1);
        let (_through, folded) = next_fold_turn(&rows).expect("the middle turn is folded");
        assert!(folded.iter().any(|(_, body)| body.contains("AutoTune is not available")));
        assert!(plan.recent.iter().any(|(_, body)| body.contains("step 3")));
        assert!(plan.recent.iter().any(|(_, body)| body.contains("step 8")));
        assert!(!plan.recent.iter().any(|(_, body)| body.contains("First goal")));
        assert!(!plan.recent.iter().any(|(_, body)| body.contains("AutoTune is not available")));
        let alone = render_context(&plan_context(&[msg(1, "user", "Check the log.")]));
        assert!(alone.contains("user: Check the log."));
        assert!(!alone.contains("user turns follow it"));
    }

    #[test]
    fn a_folded_note_replaces_the_covered_messages() {
        let mut rows = vec![
            msg(1, "user", "First goal: tune the notch."),
            msg(2, "assistant", "Manual tuning it is."),
            msg(3, "user", "AutoTune is not available."),
            msg(4, "compact", r#"{"through":4,"text":"Constraints: User cannot use AutoTune."}"#),
        ];
        for n in 5..=10 {
            rows.push(msg(n, "user", &format!("step {n}")));
        }
        let plan = plan_context(&rows);
        let text = render_context(&plan);
        assert!(text.contains("First goal: tune the notch."));
        assert!(text.contains("User cannot use AutoTune"));
        assert!(!text.contains("Manual tuning it is."));
        assert!(!text.contains("AutoTune is not available."));
        assert!(text.contains("step 10"));
    }

    #[test]
    fn the_recent_turns_keep_six_tool_rows() {
        let mut rows = vec![msg(1, "user", "Check the log.")];
        for i in 0..20 {
            rows.push(msg(2 + i, "tool", &format!("batch {i}")));
        }
        rows.push(msg(30, "assistant", "Done."));
        rows.push(msg(31, "user", "Apply it."));
        let plan = plan_context(&rows);
        let tools: Vec<_> = plan.recent.iter().filter(|(role, _)| role == "tool").map(|(_, body)| body.clone()).collect();
        assert_eq!(tools.len(), 20);
        assert!(tools[0].contains("batch 0"));
        assert!(tools[19].contains("batch 19"));
    }

    #[test]
    fn a_large_window_keeps_two_turns_and_folds_the_rest() {
        let mut rows = vec![msg(1, "user", "First.")];
        for n in 2..=9 {
            rows.push(msg(n * 10, "user", &format!("turn {n} {}", "y".repeat(30_000))));
        }
        let plan = plan_context(&rows);
        let users: Vec<_> = plan.recent.iter().filter(|(role, _)| role == "user").map(|(_, body)| body.clone()).collect();
        assert_eq!(users.len(), 5);
        assert!(users[0].contains("turn 5"));
        assert!(users[4].contains("turn 9"));
        assert!(!users.iter().any(|body| body.contains("turn 4")));
        let (_through, lines) = next_fold_turn(&rows).expect("dropped turns are folded");
        assert!(lines.iter().any(|(_, body)| body.contains("turn 2")));
        assert!(!lines.iter().any(|(_, body)| body.contains("turn 8")));
    }

    #[test]
    fn the_next_summary_adds_one_turn() {
        let mut rows = vec![
            msg(1, "user", "First goal: tune the notch."),
            msg(2, "user", "AutoTune is not available."),
            msg(3, "assistant", "Manual tuning it is."),
            msg(4, "tool", "notch peak 118 Hz"),
        ];
        for n in 5..=10 {
            rows.push(msg(n, "user", &format!("step {n}")));
        }
        let (through, lines) = next_fold_turn(&rows).expect("one turn");
        assert_eq!(through, 4);
        assert!(lines.iter().any(|(_, body)| body.contains("AutoTune is not available")));
        assert!(lines.iter().any(|(_, body)| body.contains("Manual tuning")));
        assert!(lines.iter().any(|(_, body)| body.contains("118 Hz")));
        assert!(!lines.iter().any(|(_, body)| body.contains("step ")));
        rows.push(msg(11, "compact", r#"{"through":4,"text":"Constraints: no AutoTune."}"#));
        assert!(next_fold_turn(&rows).is_none());
        rows.push(msg(12, "user", "step 12"));
        let (through, lines) = next_fold_turn(&rows).expect("the turn that left the window");
        assert_eq!(through, 5);
        assert!(lines.iter().any(|(_, body)| body.contains("step 5")));
        assert!(!lines.iter().any(|(_, body)| body.contains("step 6")));
        assert!(!lines.iter().any(|(_, body)| body.contains("AutoTune")));
    }

    #[test]
    fn a_download_wait_follows_the_log_size() {
        assert_eq!(log_download_wait_s(0, None), 180);
        assert_eq!(log_download_wait_s(8_449_246, None), 1_498);
        assert_eq!(log_download_wait_s(8_449_246, Some(30)), 30);
        assert_eq!(log_download_wait_s(8_449_246, Some(99_999)), 3_600);
        assert!(call_again(&json!({"error": "DataFlash log download is still in progress; try the same log ID again"})));
        assert!(!call_again(&json!({"id": "logs/a.bin", "complete": true})));
    }

    #[test]
    fn provider_model_uses_the_saved_provider() {
        assert_eq!(provider_model("gemini", "gemini-custom").unwrap().adapter_kind, genai::adapter::AdapterKind::Gemini);
        assert_eq!(provider_model("openai", "gpt-custom").unwrap().adapter_kind, genai::adapter::AdapterKind::OpenAI);
        assert_eq!(provider_model("xai", "grok-custom").unwrap().adapter_kind, genai::adapter::AdapterKind::Xai);
        assert_eq!(provider_model("anthropic", "claude-custom").unwrap().adapter_kind, genai::adapter::AdapterKind::Anthropic);
        assert!(provider_model("other", "m").is_err());
    }

    #[test]
    fn osd_screens_come_from_the_parameters() {
        let params: std::collections::HashMap<String, f64> = [
            ("OSD_TYPE", 1.0),
            ("OSD1_ENABLE", 1.0),
            ("OSD1_GPSLAT_EN", 1.0),
            ("OSD1_GPSLAT_X", 9.0),
            ("OSD1_GPSLAT_Y", 13.0),
            ("OSD1_NEW_THING_EN", 0.0),
            ("OSD1_NEW_THING_X", 1.0),
            ("OSD1_NEW_THING_Y", 1.0),
            ("OSD1_HALF_EN", 1.0),
            ("OSD2_ENABLE", 0.0),
            ("OSD5_PARAM1_EN", 1.0),
        ].into_iter().map(|(name, value)| (name.to_string(), value)).collect();
        let screens = osd_screens(&params);
        assert_eq!(screens.as_array().unwrap().len(), 2);
        assert_eq!(screens[0]["shown"], json!({ "GPSLAT": [9, 13] }));
        assert_eq!(screens[0]["not_shown"], json!(["NEW_THING"]));
        assert_eq!(screens[1]["on"], json!(false));
        assert!(wizard_frame_ok("osd", "copter").is_ok() && wizard_frame_ok("osd", "plane").is_ok());
    }

    /// The low end of a rover's throttle stick is full reverse, so its rest is the trim.
    #[test]
    fn a_rovers_throttle_rests_at_its_trim() {
        let mut sample = Sample::empty();
        sample.frame = "copter".into();
        assert_eq!(stick_rest(&sample), None);
        sample.frame = "rover".into();
        assert_eq!(stick_rest(&sample), Some(1500));
        sample.params.insert("RC3_TRIM".into(), 1488.0);
        assert_eq!(stick_rest(&sample), Some(1488));
        sample.params.insert("RCMAP_THROTTLE".into(), 2.0);
        sample.params.insert("RC2_TRIM".into(), 1510.0);
        assert_eq!(stick_rest(&sample), Some(1510));
        assert_eq!((crate::agent::stick_pwm(0.0, 1100), crate::agent::stick_pwm(1.0, 1100), crate::agent::stick_pwm(-1.0, 1100), crate::agent::stick_pwm(0.5, 1500)), (1100, 2000, 1000, 1750));
    }

    #[test]
    fn commands_put_their_words_in_the_right_parameters() {
        let parse_mav_cmd_spec = |val: &Value| parse_mav_cmd_spec(val, "rover");
        let spec = parse_mav_cmd_spec(&json!({ "command": "DO_REPOSITION", "params": { "lat": 50.5, "lon": 30.5, "speed_mps": 4 } })).unwrap();
        assert_eq!((&spec.payload["op"], &spec.payload["frame"], &spec.payload["lat"], &spec.payload["lon"]), (&json!("command_int"), &json!(3), &json!(50.5), &json!(30.5)), "ArduPilot refuses a place in a COMMAND_LONG");
        assert!(serde_json::from_value::<crate::link::Cmd>(spec.payload.clone()).is_ok(), "{}", spec.payload);
        assert_eq!((&spec.payload["param1"], &spec.payload["param2"]), (&json!(4.0), &json!(1.0)), "the speed is param1, and param2 lets it change to GUIDED");
        let spec = parse_mav_cmd_spec(&json!({ "command": "DO_SET_REVERSE", "params": { "on": true } })).unwrap();
        assert_eq!((&spec.payload["command"], &spec.payload["param1"], spec.title.as_str()), (&json!(194), &json!(1.0), "Drive in reverse"));
        assert_eq!(parse_mav_cmd_spec(&json!({ "command": "DO_SET_REVERSE", "params": { "param1": 0 } })).unwrap().title, "Drive forwards");
        assert!(parse_mav_cmd_spec(&json!({ "command": "DO_SET_REVERSE", "params": { "reverse": 1 } })).is_err_and(|e| e.contains("`on`")), "another word is not a request to drive forwards");
        let spec = parse_mav_cmd_spec(&json!({ "command": "DO_REPOSITION", "params": { "param5": 50.5, "param6": 30.5 } })).unwrap();
        assert_eq!((&spec.payload["lat"], &spec.payload["lon"]), (&json!(50.5), &json!(30.5)), "the raw names carry the place too");
        assert!(parse_mav_cmd_spec(&json!({ "command": "DO_REPOSITION", "params": { "speed_mps": 2 } })).is_err_and(|e| e.contains("`lat`")));
        assert!(parse_mav_cmd_spec(&json!({ "command": "DO_REPOSITION", "params": { "lat": 50.5, "lon": 30.5, "yaw_deg": 90 } })).is_err_and(|e| e.contains("heading")));
        assert!(parse_mav_cmd_spec(&json!({ "command": "DO_SET_HOME", "params": { "lat": 50.5, "lon": 30.5 } })).is_err_and(|e| e.contains("sea level")));
        assert!(parse_mav_cmd_spec(&json!({ "command": "DO_SET_HOME", "params": { "param1": 1 } })).is_ok(), "home where the vehicle is needs no place");
    }

    #[test]
    fn a_reposition_in_the_air_names_its_altitude() {
        let go = json!({ "command": "DO_REPOSITION", "params": { "lat": 50.5, "lon": 30.5 } });
        for frame in ["copter", "plane"] {
            assert!(parse_mav_cmd_spec(&go, frame).is_err_and(|e| e.contains("`alt_m`")), "{frame}: 0 would be the height of home");
        }
        let go = json!({ "command": "DO_REPOSITION", "params": { "lat": 50.5, "lon": 30.5, "alt_m": 20 } });
        assert_eq!(parse_mav_cmd_spec(&go, "copter").unwrap().payload["alt"], json!(20.0));
        let fast = json!({ "command": "DO_REPOSITION", "params": { "lat": 50.5, "lon": 30.5, "alt_m": 20, "speed_mps": 5 } });
        assert!(parse_mav_cmd_spec(&fast, "copter").is_err_and(|e| e.contains("DO_CHANGE_SPEED")), "ArduCopter reads no speed there");
        let up = parse_mav_cmd_spec(&json!({ "command": "NAV_TAKEOFF", "params": { "alt_m": 10 } }), "copter").unwrap();
        assert_eq!((&up.payload["op"], &up.payload["param7"]), (&json!("command_long"), &json!(10.0)));
    }

    #[test]
    fn chat_tools_follow_the_schema() {
        let tools = chat_tools(&tool_schema());
        let schema = tool_schema();
        let listed = schema.as_array().expect("schema");
        assert_eq!(tools.len(), listed.len());
        assert!(tools.iter().any(|tool| tool.name.to_string() == "log_compute"));
        assert!(tools.iter().any(|tool| tool.name.to_string() == "wizard_widget"));
        assert!(wizard_name_ok("accel") && wizard_name_ok("board_orientation") && wizard_name_ok("compass") && wizard_name_ok("compass_orient") && wizard_name_ok("compass_mot") && wizard_name_ok("motors") && wizard_name_ok("radio_ends") && wizard_name_ok("radio_directions") && !wizard_name_ok("radio") && wizard_name_ok("modes") && wizard_name_ok("battery_sensor") && wizard_name_ok("battery_voltage") && wizard_name_ok("battery_current") && !wizard_name_ok("battery") && wizard_name_ok("failsafe") && wizard_name_ok("failsafe_test") && wizard_name_ok("frame") && wizard_name_ok("arming_checks") && wizard_name_ok("servos") && wizard_name_ok("airspeed") && wizard_name_ok("airframe"));
        assert!(!wizard_name_ok("horizon") && !wizard_name_ok(""));
        assert_eq!(wizard_vehicles(wizard_frame_ok("accel", "plane").unwrap()), "a copter, a plane or a rover");
        assert_eq!(wizard_vehicles(wizard_frame_ok("board_orientation", "copter").unwrap()), "a copter, a plane or a rover");
        assert_eq!(wizard_vehicles(wizard_frame_ok("motors", "copter").unwrap()), "a copter or a rover");
        assert_eq!(wizard_vehicles(wizard_frame_ok("servos", "plane").unwrap()), "a plane");
        assert_eq!(wizard_vehicles(wizard_frame_ok("airspeed", "plane").unwrap()), "a plane");
        assert!(wizard_frame_ok("frame", "rover").is_ok() && wizard_frame_ok("motors", "rover").is_ok() && wizard_frame_ok("failsafe_test", "rover").is_ok());
        assert_eq!(wizard_frame_ok("compass_mot", "rover").err().unwrap(), "compass_mot is for a copter.");
        assert_eq!(wizard_frame_ok("airframe", "rover").err().unwrap(), "airframe is for a plane.");
        // The model is offered every window this app opens.
        let names = schema.as_array().unwrap().iter().find(|t| t["name"] == "wizard_widget").unwrap()["parameters"]["properties"]["wizard"]["enum"].as_array().unwrap().len();
        assert_eq!(names, 21);
        assert!(wizard_frame_ok("servos", "copter").is_err());
        assert!(wizard_frame_ok("motors", "plane").is_err());
        assert!(wizard_frame_ok("airspeed", "").is_err());
        assert!(wizard_frame_ok("failsafe", "copter").is_ok() && wizard_frame_ok("failsafe", "plane").is_ok());
        assert_eq!(wizard_line(&json!({"title": "  Калібрування   компаса  "}), "title", 80).unwrap(), "Калібрування компаса");
        assert!(wizard_line(&json!({"title": ""}), "title", 80).is_err());
        assert!(wizard_line(&json!({"title": "x".repeat(81)}), "title", 80).is_err());
        let (steps, motors) = motor_scope(&json!({"steps": ["direction", "direction"], "motors": [3]})).unwrap();
        assert_eq!(steps, vec!["direction".to_string()]);
        assert_eq!(motors, vec![3]);
        assert!(motor_scope(&json!({})).unwrap().0.is_empty());
        assert!(motor_scope(&json!({"steps": ["spin"]})).is_err());
        assert!(motor_scope(&json!({"motors": [0]})).is_err());
        assert!(motor_scope(&json!({"motors": [13]})).is_err());
        assert!(tools.iter().any(|tool| tool.schema.is_some()));
    }

    #[test]
    fn quiet_models_keep_reasoning_effort_none() {
        assert!(matches!(reasoning_effort("openai", "gpt-6-sol", "high"), Some(genai::chat::ReasoningEffort::None)));
        assert!(matches!(reasoning_effort("openai", "gpt-6.1-sol", ""), Some(genai::chat::ReasoningEffort::Low)));
        assert_eq!(default_model("openai"), "gpt-6.1-sol");
        assert!(matches!(reasoning_effort("xai", "gpt-6-luna", ""), Some(genai::chat::ReasoningEffort::None)));
        assert!(reasoning_effort("openai", "gpt-4.1", "high").is_none());
        assert!(matches!(reasoning_effort("gemini", "gemini-3", "medium"), Some(genai::chat::ReasoningEffort::Medium)));
        assert!(reasoning_effort("gemini", "gemini-3", "").is_none());
        let quiet = turn_options("openai", "gpt-6-sol", "high");
        assert!(matches!(quiet.reasoning_effort, Some(genai::chat::ReasoningEffort::None)));
        assert_eq!(turn_options("anthropic", "claude", "low").max_tokens, None);
    }

    #[test]
    fn a_steer_joins_the_open_user_message() {
        let mut messages = vec![genai::chat::ChatMessage::user("measure the rate loop")];
        append_steer(&mut messages, "use the attached file");
        assert_eq!(messages.len(), 1);
        assert!(messages[0].content.texts().join("\n").contains("steer: use the attached file"));
        messages.push(genai::chat::ChatMessage::assistant("looking"));
        append_steer(&mut messages, "also pitch");
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[2].role, genai::chat::ChatRole::User);
    }

    #[test]
    fn a_step_shows_its_own_thoughts_and_the_words_before_its_tools() {
        let gen = begin_live("thought-step");
        live_thought("Stabilize, then AltHold");
        live_thought("Stabilize, then AltHold. FlowHold is next.");
        live_reply("Reading the modes.");
        let shown = live_status("thought-step");
        assert_eq!(shown["thought"], "Stabilize, then AltHold. FlowHold is next.");
        assert_eq!(shown["reply"], "Reading the modes.");
        live_thinking();
        let next = live_status("thought-step");
        assert_eq!(next["thought"], "");
        assert_eq!(next["reply"], "");
        end_live(gen);
    }

    #[test]
    fn the_cards_of_one_step_share_one_time() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE ai_proposal (id TEXT PRIMARY KEY, chat_id TEXT NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL);").unwrap();
        for (id, chat, status, at) in [("older", "a", "pending", 90), ("p", "a", "pending", 100), ("filter", "a", "pending", 101), ("done", "a", "applied", 101), ("other", "b", "pending", 101)] {
            c.execute("INSERT INTO ai_proposal (id, chat_id, status, created_at) VALUES (?1,?2,?3,?4)", rusqlite::params![id, chat, status, at]).unwrap();
        }
        super::stamp_cards(&c, "a", "pending", 100);
        let at = |id: &str| c.query_row("SELECT created_at FROM ai_proposal WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        assert!(at("p") > 101 && at("p") == at("filter"), "a list stored over two seconds is one card");
        assert_eq!((at("older"), at("done"), at("other")), (90, 101, 101));
    }

    #[test]
    fn a_chat_about_a_board_takes_its_key_once_it_is_linked() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE ai_chat (id TEXT PRIMARY KEY, vehicle_key TEXT NOT NULL);
            CREATE TABLE controllers (controller_key TEXT PRIMARY KEY);
            INSERT INTO controllers VALUES ('board:SAVED');
            INSERT INTO ai_chat VALUES ('migration', 'board:SPEEDYBEEF405V3'), ('saved', 'board:SAVED'), ('other', '00FF');").unwrap();
        let mut sample = Sample::empty();
        sample.boot_uid = "00AB".into();
        let key = |id: &str| c.query_row("SELECT vehicle_key FROM ai_chat WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap();
        sample.ok = false;
        super::follow_board(&c, "migration", &sample);
        assert_eq!(key("migration"), "board:SPEEDYBEEF405V3");
        sample.ok = true;
        for id in ["migration", "saved", "other"] {
            super::follow_board(&c, id, &sample);
        }
        assert_eq!((key("migration").as_str(), key("saved").as_str(), key("other").as_str()), ("00AB", "board:SAVED", "00FF"), "a chat with a board of its own keeps it");
    }

    #[test]
    fn a_steps_thoughts_stay_in_the_chat_and_out_of_the_models_context() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE ai_message (id INTEGER PRIMARY KEY AUTOINCREMENT, chat_id TEXT NOT NULL, role TEXT NOT NULL, body TEXT NOT NULL, created_at INTEGER NOT NULL);").unwrap();
        assert_eq!(super::save_thought(&c, "c", " ", ""), None);
        let row = super::save_thought(&c, "c", "**Checking the board**", "Reading the board.").unwrap();
        let body = |id: i64| c.query_row("SELECT body FROM ai_message WHERE id=?1", [id], |r| r.get::<_, String>(0)).ok()
            .map(|text| serde_json::from_str::<Value>(&text).unwrap());
        assert_eq!(body(row), Some(json!({ "thought": "**Checking the board**", "said": "Reading the board." })));
        super::unsay(&c, row, "**Checking the board**");
        assert_eq!(body(row), Some(json!({ "thought": "**Checking the board**" })));
        super::unsay(&c, row, "");
        assert_eq!(body(row), None);
        let rows: Vec<MsgRow> = [(1, "user", "first"), (2, "thought", "{\"thought\":\"secret\"}"), (3, "assistant", "done"), (4, "user", "second")]
            .into_iter().map(|(id, role, body)| MsgRow { id, role: role.into(), body: body.into() }).collect();
        assert!(plan_context(&rows).recent.iter().all(|(role, body)| role != "thought" && !body.contains("secret")));
    }

    #[test]
    #[ignore = "calls the configured provider"]
    fn a_configured_provider_replies() {
        let secrets = load_secrets();
        let ready: Vec<_> = secrets.into_iter().filter(|(_, key)| !key.trim().is_empty()).collect();
        if ready.is_empty() {
            return;
        }
        for (provider, key) in ready {
            let model = saved_provider_model(&provider).unwrap_or_else(|| default_model(&provider).to_string());
            let text = call_provider(&provider, &model, &key, "Reply with the single word OK.", &[])
                .unwrap_or_else(|err| panic!("{provider} {model} compact: {err}"));
            assert!(!text.trim().is_empty(), "{provider} {model} compact");
            let messages = vec![genai::chat::ChatMessage::user("Reply with the single word OK.")];
            let turn = provider_turn(&provider, &model, &key, "low", "Reply with the single word OK.", &messages, &tool_schema())
                .unwrap_or_else(|err| panic!("{provider} {model} stream: {err}"));
            assert!(turn.calls.is_empty(), "{provider} {model} stream called a tool");
            assert!(!turn.text.trim().is_empty(), "{provider} {model} stream");
            let ask = vec![genai::chat::ChatMessage::user("Call vehicle_state now.")];
            let tool_turn = provider_turn(&provider, &model, &key, "low", "Call the vehicle_state tool. Do not answer before that call.", &ask, &tool_schema())
                .unwrap_or_else(|err| panic!("{provider} {model} tools: {err}"));
            assert!(tool_turn.calls.iter().any(|call| call.fn_name == "vehicle_state"), "{provider} {model} did not call vehicle_state");
            let assistant = tool_turn.assistant.expect("tool turn keeps the assistant message");
            let responses: Vec<genai::chat::ToolResponse> = tool_turn.calls.iter().map(|call| {
                genai::chat::ToolResponse::from_tool_call(call, r#"{"linked":false}"#)
            }).collect();
            let mut follow = ask;
            follow.push(assistant);
            follow.push(genai::chat::ChatMessage::tool(responses));
            let next = provider_turn(&provider, &model, &key, "low", "Call the vehicle_state tool. Do not answer before that call.", &follow, &tool_schema())
                .unwrap_or_else(|err| panic!("{provider} {model} tool result: {err}"));
            assert!(!next.text.trim().is_empty() || !next.calls.is_empty(), "{provider} {model} tool result");
        }
    }

    #[test]
    fn change_tools_state_the_result_and_leave_safe_mode_to_the_turn() {
        let tools = tool_schema();
        let list = tools.as_array().expect("schema");
        for name in ["script_write", "script_delete", "script_restart", "file_write", "file_delete", "mission_edit"] {
            let desc = list.iter()
                .find(|tool| tool["name"] == name)
                .and_then(|tool| tool["description"].as_str())
                .unwrap_or("");
            assert!(desc.contains("`hold` when the change waits for the user's card"), "{name}: {desc}");
            assert!(!desc.to_lowercase().contains("safe mode"), "the rule lives in the turn's safe-mode paragraph: {name}");
        }
        let write = list.iter()
            .find(|tool| tool["name"] == "script_write")
            .and_then(|tool| tool["description"].as_str())
            .unwrap_or("");
        assert!(write.contains("English ASCII"), "{write}");
        assert!(write.contains("Only comments may be in the user's language"), "{write}");
        let read = list.iter()
            .find(|tool| tool["name"] == "script_read")
            .and_then(|tool| tool["description"].as_str())
            .unwrap_or("");
        assert!(read.contains("Lua editor quote"), "{read}");
        assert!(super::skill_doc("scripts").unwrap().body.contains("nothing runs until `SCR_ENABLE` is 1 and the vehicle reboots"));
        assert!(!write.contains("If scripting is off"), "{write}");
    }

    #[test]
    fn a_script_quote_keeps_the_selection_and_the_source() {
        let body = json!({
            "name": "ccrp.lua",
            "start": 25,
            "end": 31,
            "selection": "local x = 1",
            "body": "full source",
            "dirty": true,
        }).to_string();
        let rows = vec![
            MsgRow { id: 1, role: "user".into(), body: "why this line".into() },
            MsgRow { id: 2, role: "quote".into(), body },
        ];
        let text = render_context(&plan_context(&rows));
        assert!(text.contains("why this line"), "{text}");
        assert!(text.contains("ccrp.lua"), "{text}");
        assert!(text.contains("lines 25-31"), "{text}");
        assert!(text.contains("local x = 1"), "{text}");
        assert!(text.contains("full source"), "{text}");
        assert!(text.contains("unsaved"), "{text}");
        assert!(text.contains("script_read"), "{text}");
    }

    #[test]
    fn a_setup_view_names_the_step_the_field_and_the_draft() {
        let sent = json!({ "view": {
            "view": "setup", "vehicle": "plane", "step": "servos", "title": "Outputs", "focus": "THR_MAX",
            "draft": [{ "param": "THR_MAX", "from": 75.0, "to": 80.0 }, { "param": "SERVO5_FUNCTION", "from": null, "to": 21.0 }],
            "warnings": [], "extra": "x".repeat(5000),
        } });
        let body = setup_view_body(&sent).expect("view");
        assert!(body.len() < 1024, "{body}");
        assert!(!body.contains("extra"), "{body}");
        let rows = vec![
            MsgRow { id: 1, role: "user".into(), body: "is this right".into() },
            MsgRow { id: 2, role: "view".into(), body },
        ];
        let text = render_context(&plan_context(&rows));
        assert!(text.contains("Setup › Outputs, looking at THR_MAX"), "{text}");
        assert!(text.contains("THR_MAX 75 → 80; SERVO5_FUNCTION not set → 21"), "{text}");
        assert!(text.contains("setup_status(section: \"servos\")"), "{text}");
        assert!(setup_view_body(&json!({ "view": { "step": "" } })).is_none());
    }

    #[test]
    fn a_setup_state_the_window_stopped_publishing_says_so() {
        let sample = Sample { ok: true, ..Sample::empty() };
        let state = json!({ "vehicle": "copter", "steps": [{ "id": "failsafe", "title": "Failsafes", "state": "warn", "reason": "Disabled", "params": [] }] });
        let put = |at: i64| *SETUP_STATUS.lock().unwrap() = Some((state.clone(), at));
        put(super::now());
        for section in ["", "failsafe"] {
            assert!(!setup_status(section, &sample)["note"].as_str().unwrap().contains("published for this long"), "{section}");
        }
        put(super::now() - 900);
        for section in ["", "failsafe"] {
            let out = setup_status(section, &sample);
            assert!(out["note"].as_str().unwrap().contains("published for this long"), "{out}");
            assert!(out["age_s"].as_i64().unwrap() >= 900, "{out}");
        }
        *SETUP_STATUS.lock().unwrap() = None;
    }

    #[test]
    fn mission_and_lua_views_describe_their_screen() {
        let mission = setup_view_body(&json!({ "view": {
            "view": "mission", "vehicle": "plane", "step": "mission", "title": "Mission",
            "detail": { "points": 3, "alt_m": 60, "finish": "rtl", "legs_m": [250, 180, 300, 420], "total_m": 1150,
                "sharpest_turn_deg": 135, "nav": { "NAVL1_PERIOD": 17, "NAVL1_DAMPING": 0.75, "WP_RADIUS": null, "AIRSPEED_CRUISE": 15, "X": 1 },
                "mode": "AUTO", "current_wp": 2, "lat": 50.1 },
        } })).expect("mission view");
        assert!(!mission.contains("lat") && !mission.contains("\"X\""), "{mission}");
        let lua = setup_view_body(&json!({ "view": { "view": "lua", "vehicle": "copter", "detail": { "file": "hello.lua", "unsaved": true } } })).expect("lua view");
        assert!(setup_view_body(&json!({ "view": { "view": "lua", "detail": { "file": "../x.lua" } } })).is_none());
        let rows = vec![
            MsgRow { id: 1, role: "user".into(), body: "check it".into() },
            MsgRow { id: 2, role: "view".into(), body: mission },
            MsgRow { id: 3, role: "view".into(), body: lua },
        ];
        let text = render_context(&plan_context(&rows));
        assert!(text.contains("plan of 3 waypoint(s) at 60 m above home, ending with RTL"), "{text}");
        assert!(text.contains("Legs from home, in metres: 250, 180, 300, 420; total 1150 m"), "{text}");
        assert!(text.contains("Sharpest turn 135°"), "{text}");
        assert!(text.contains("WP_RADIUS not read"), "{text}");
        assert!(text.contains("Mode AUTO, target waypoint 2"), "{text}");
        assert!(text.contains("hello.lua open in the editor. It has unsaved edits"), "{text}");
    }

    fn saved_provider_model(provider: &str) -> Option<String> {
        let path = crate::db::data_dir().join("catalog.sqlite3");
        let connection = Connection::open(path).ok()?;
        connection.query_row(
            "SELECT model FROM ai_provider WHERE provider=?1 AND model<>''",
            [provider],
            |row| row.get(0),
        ).ok()
    }
}

#[cfg(test)]
mod turn_model_tests {
    use super::turn_model;

    #[test]
    fn cloud_always_uses_its_one_model() {
        // Cloud names no model: the server picks it.
        let cloud = ("cloud".to_string(), String::new());
        assert_eq!(turn_model("openai".into(), "gpt-6-luna".into(), true, false), cloud);
        assert_eq!(turn_model("gemini".into(), "gemini-3.8-flash".into(), true, false), cloud);
        // An own key keeps its provider and model.
        assert_eq!(turn_model("openai".into(), "gpt-6-sol".into(), false, false), ("openai".into(), "gpt-6-sol".into()));
        // A development build keeps a model the turn names.
        let named = turn_model("openai".into(), "gpt-6-luna".into(), true, true);
        assert_eq!(named == cloud, !cfg!(debug_assertions));
    }
}

#[cfg(test)]
mod log_file_tests {
    use super::log_file;
    use serde_json::json;

    #[test]
    fn a_garbled_id_falls_back_to_the_attached_log() {
        let attached = "imported/251cc83934bf83ce_wing.bin";
        assert_eq!(log_file(&json!({"file": "imported/251bc83934bf83ce_wing.bin"}), attached), attached);
        assert_eq!(log_file(&json!({}), attached), attached);
        assert_eq!(log_file(&json!({"file": ""}), attached), attached);
        // Without an attached log the model's id stands, and the tool reports it.
        assert_eq!(log_file(&json!({"file": "imported/none.bin"}), ""), "imported/none.bin");
    }
}

#[cfg(test)]
mod eval_dump {
    use super::{conn, fit_result, run_tool, safe_mode_clause, system_prompt, tool_schema, tool_text, turn_tools, SKILL_ROOT};
    use crate::link::Sample;
    use serde_json::{json, Value};
    use std::io::BufRead;

    /// Tools that only read a local log or the bundled docs. Everything else answers as if no vehicle is linked.
    fn eval_reads(name: &str) -> bool {
        name == "list_logs" || name.starts_with("log_") || name == "param_doc" || name == "ardupilot_doc" || name == "frame_layout"
            || name == "show_chart" || name == "show_spectrum" || name == "show_spectrogram" || name == "show_pid_response" || name == "suggest_next" || name == "work_plan"
    }

    /// Local log tools over stdin, for driving them from another process. Run with LOCALAPPDATA set to a scratch dir.
    /// One JSON request per line; one `EVAL>`-prefixed JSON reply per line.
    ///   {"op":"import","path":...}  {"op":"prompt","lang":"uk","log_id":...}  {"op":"call","name":...,"args":{},"log_id":...}
    #[test]
    #[ignore]
    fn tool_server() {
        let sample = Sample::empty();
        let (tx, _rx) = std::sync::mpsc::channel();
        let c = conn().expect("db");
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let req: Value = serde_json::from_str(&line).unwrap_or(json!({}));
            let reply = match req["op"].as_str().unwrap_or("") {
                "import" => {
                    let path = req["path"].as_str().unwrap_or("");
                    match std::fs::read(path) {
                        Ok(bytes) => {
                            let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("log.bin");
                            crate::dflog::import_log(&bytes, name).unwrap_or_else(|e| json!({ "error": e }))
                        }
                        Err(e) => json!({ "error": e.to_string() }),
                    }
                }
                "prompt" => {
                    // This harness runs only log and doc reads, so those two skills are declared from the start.
                    let skills = vec!["logs".to_string(), "docs".to_string()];
                    json!({
                        "system": system_prompt(req["lang"].as_str().unwrap_or("en"), &sample, false, req["log_id"].as_str().unwrap_or(""), false, &skills, req["detailed"].as_bool().unwrap_or(false)),
                        "tools": turn_tools(&skills),
                    })
                }
                "call" => {
                    let name = req["name"].as_str().unwrap_or("");
                    let text = if eval_reads(name) {
                        tool_text(&fit_result(name, run_tool(name, &req["args"], &sample, &c, &tx, "eval", req["log_id"].as_str().unwrap_or(""))), &mut Default::default())
                    } else {
                        json!({ "ok": false, "error": "No vehicle is linked in this session. Only the attached log and docs are available." }).to_string()
                    };
                    json!({ "text": text })
                }
                "quit" => break,
                _ => json!({ "error": "unknown op" }),
            };
            println!("EVAL>{}", reply);
        }
    }

    /// The fixed parts of a hosted request, for the model comparison in arduloops-api.
    /// ARDULOOPS_EVAL_OUT=<file> cargo test --lib eval_dump -- --ignored
    #[test]
    #[ignore]
    fn dump_request_parts() {
        let out = std::env::var("ARDULOOPS_EVAL_OUT").expect("ARDULOOPS_EVAL_OUT");
        let body = serde_json::json!({
            "skill_root": SKILL_ROOT,
            "safe_mode_off": safe_mode_clause(false),
            "tools": tool_schema(),
        });
        std::fs::write(out, serde_json::to_string_pretty(&body).unwrap()).unwrap();
    }
}

#[cfg(test)]
mod tool_guard_tests {
    use super::guard_tool;
    use serde_json::{json, Value};

    #[test]
    fn a_tool_that_returns_is_passed_through() {
        assert_eq!(guard_tool(|| json!({ "ok": true, "value": 3 })), json!({ "ok": true, "value": 3 }));
        assert_eq!(guard_tool(|| json!("text")), json!("text"));
    }

    #[test]
    fn a_tool_that_panics_answers_with_an_error() {
        let out = guard_tool(|| panic!("boom {}", 7));
        assert_eq!(out["ok"], json!(false));
        assert_eq!(out["error"], json!("tool_failed"));
        assert_eq!(out["detail"], json!("boom 7"));
        assert!(out["note"].as_str().unwrap().contains("not a finding"));

        // A fixed message, and a failure raised by the language itself: an index past the end.
        assert_eq!(guard_tool(|| panic!("fixed"))["detail"], json!("fixed"));
        let rows: Vec<u8> = Vec::new();
        let at = rows.len() + 3;
        let out = guard_tool(|| json!(rows[at]));
        assert_eq!(out["error"], json!("tool_failed"));
        assert!(out["detail"].as_str().unwrap().contains("index out of bounds"), "{out}");

        // A payload that is not text still answers.
        let out = guard_tool(|| -> Value { std::panic::panic_any(42u8) });
        assert_eq!(out["detail"], json!("no detail"));
    }

    #[test]
    fn the_next_tool_runs_after_one_failed() {
        let _ = guard_tool(|| panic!("first"));
        assert_eq!(guard_tool(|| json!({ "ok": true })), json!({ "ok": true }));
    }
}

#[cfg(test)]
mod mission_tool_tests {
    use super::{mission_change_text, mission_edit_plan, mission_from_board, mission_items_check, mission_offset_m, mission_start, mission_to_home, mission_to_splines, tool_schema};
    use serde_json::{json, Value};

    fn board_item(seq: u32, cmd: u32, frame: u32, lat: f64, lon: f64, alt: f64, p1: f64) -> Value {
        json!({ "seq": seq, "cmd": cmd, "frame": frame, "p1": p1, "p2": 0.0, "p3": 0.0, "p4": 0.0, "lat": lat, "lon": lon, "alt": alt })
    }

    /// Home, takeoff where it was planned, two waypoints (one holds 5 s), a speed change, a loiter, RTL.
    fn planned_far_away() -> Vec<Value> {
        let mut speed = board_item(3, 178, 2, 0.0, 0.0, 0.0, 1.0);
        speed["p2"] = json!(8.0);
        vec![
            board_item(0, 16, 0, -35.3632, 149.1652, 584.0, 0.0),
            board_item(1, 22, 3, -35.3632, 149.1652, 30.0, 0.0),
            board_item(2, 16, 3, -35.3622, 149.1652, 30.0, 5.0),
            speed,
            board_item(4, 16, 3, -35.3622, 149.1665, 40.0, 0.0),
            board_item(5, 19, 3, -35.3632, 149.1665, 40.0, 20.0),
            board_item(6, 20, 2, 0.0, 0.0, 0.0, 0.0),
        ]
    }

    fn metres(a: &Value, b: &Value) -> (f64, f64) {
        mission_offset_m((a["lat"].as_f64().unwrap(), a["lon"].as_f64().unwrap()), (b["lat"].as_f64().unwrap(), b["lon"].as_f64().unwrap()))
    }

    #[test]
    fn waypoints_become_splines_and_nothing_else_changes() {
        let items = mission_from_board(&planned_far_away()).unwrap();
        let (out, summary) = mission_to_splines(&items, &[]).unwrap();
        assert_eq!(summary["converted_items"], json!([2, 4]));
        let kinds: Vec<&str> = out.iter().map(|it| it["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["waypoint", "takeoff", "spline", "speed", "spline", "loiter_time", "rtl"]);
        assert_eq!(out[2]["p1"], json!(5.0), "the hold time stays");
        assert_eq!(out[2]["lat"], items[2]["lat"]);
        assert_eq!(out[4]["alt"], json!(40.0));
        mission_items_check(&out).unwrap();

        let (one, _) = mission_to_splines(&items, &[4]).unwrap();
        assert_eq!(one[2]["kind"], "waypoint");
        assert_eq!(one[4]["kind"], "spline");
        assert!(mission_to_splines(&items, &[5]).unwrap_err().contains("loiter_time"));
        assert!(mission_to_splines(&items, &[0]).is_err());
    }

    #[test]
    fn a_rovers_mission_has_no_flying_commands() {
        let plan = |kind: &str, frame: &str| {
            let args = json!({ "op": "replace", "items": [
                { "kind": "waypoint", "lat": 0, "lon": 0, "alt": 0 },
                { "kind": kind, "lat": -35.36, "lon": 149.16, "alt": 0 },
                { "kind": "waypoint", "lat": -35.361, "lon": 149.161, "alt": 0 },
            ] });
            mission_edit_plan("replace", &args, &[], frame, Some((-35.0, 149.0)))
        };
        assert!(plan("waypoint", "rover").is_ok());
        for kind in ["takeoff", "land", "spline"] {
            assert!(plan(kind, "rover").unwrap_err().contains("Rover"), "{kind}");
        }
        assert!(plan("takeoff", "copter").is_ok() && plan("land", "plane").is_ok());
        let reverse = json!({ "op": "replace", "items": [
            { "kind": "waypoint", "lat": 0, "lon": 0, "alt": 0 },
            { "kind": "set_reverse", "p1": 1 },
            { "kind": "waypoint", "lat": -35.361, "lon": 149.161, "alt": 0 },
        ] });
        let (_, summary) = mission_edit_plan("replace", &reverse, &[], "rover", Some((-35.0, 149.0))).unwrap();
        let change = mission_change_text(&summary);
        assert!(change.contains("3 items now") && !change.contains("before"), "a replacement does not read what was there: {change}");
        assert!(mission_edit_plan("replace", &reverse, &[], "copter", Some((-35.0, 149.0))).unwrap_err().contains("ArduCopter"));
    }

    #[test]
    fn splines_are_for_copters_only() {
        let board = planned_far_away();
        let args = json!({ "op": "splines" });
        assert!(mission_edit_plan("splines", &args, &board, "copter", None).is_ok());
        let err = mission_edit_plan("splines", &args, &board, "plane", None).unwrap_err();
        assert!(err.contains("ArduCopter"), "{err}");
        let replace = json!({ "op": "replace", "items": [
            { "kind": "waypoint", "lat": 0, "lon": 0, "alt": 0 },
            { "kind": "spline", "lat": -35.36, "lon": 149.16, "alt": 30 }
        ] });
        assert!(mission_edit_plan("replace", &replace, &[], "plane", None).is_err());
        assert!(mission_edit_plan("replace", &replace, &[], "copter", Some((-35.0, 149.0))).is_ok());
    }

    #[test]
    fn the_mission_moves_onto_home_with_its_shape_and_altitudes() {
        let items = mission_from_board(&planned_far_away()).unwrap();
        let home = (50.4501, 30.5234);
        let (out, summary) = mission_to_home(&items, home).unwrap();
        // The first waypoint is the start, and it lands on home. The takeoff is at home too.
        assert_eq!(summary["start_item"], json!(2));
        assert!((out[2]["lat"].as_f64().unwrap() - home.0).abs() < 1e-9);
        assert!((out[2]["lon"].as_f64().unwrap() - home.1).abs() < 1e-9);
        assert_eq!(out[1]["lat"], json!(home.0));
        assert_eq!(out[0]["lat"], json!(home.0));
        assert_eq!(summary["moved_items"], json!(3));
        // Every leg keeps its length and bearing within a few centimetres.
        for (a, b) in [(2, 4), (4, 5), (2, 5)] {
            let before = metres(&items[a], &items[b]);
            let after = metres(&out[a], &out[b]);
            assert!((before.0 - after.0).abs() < 0.05 && (before.1 - after.1).abs() < 0.05, "{a}->{b}: {before:?} {after:?}");
        }
        for i in 1..out.len() {
            assert_eq!(out[i]["alt"], items[i]["alt"], "item {i} altitude");
        }
        // Actions without a place stay at 0, 0.
        assert_eq!(out[3]["lat"], json!(0.0));
        assert_eq!(out[6]["lon"], json!(0.0));
        assert!(summary["shift_m"].as_f64().unwrap() > 1_000_000.0);
        mission_items_check(&out).unwrap();
        assert!(mission_edit_plan("move_to_home", &json!({}), &planned_far_away(), "plane", None).unwrap_err().contains("home"));
    }

    /// What the Mission screen uploads: home and takeoff both on the current home, the waypoints far away.
    #[test]
    fn a_takeoff_stamped_with_home_does_not_hide_the_offset() {
        let home = (-35.354261, 149.17623);
        let board = vec![
            board_item(0, 16, 0, home.0, home.1, 584.0, 0.0),
            board_item(1, 22, 3, home.0, home.1, 30.0, 0.0),
            board_item(2, 16, 3, -35.3625, 149.165, 30.0, 0.0),
            board_item(3, 16, 3, -35.3615, 149.165, 30.0, 0.0),
            board_item(4, 20, 2, 0.0, 0.0, 0.0, 0.0),
        ];
        let items = mission_from_board(&board).unwrap();
        let (out, summary) = mission_to_home(&items, home).unwrap();
        assert_eq!(summary["start_item"], json!(2));
        assert!(summary["shift_m"].as_f64().unwrap() > 1_000.0, "{summary}");
        assert!((out[2]["lat"].as_f64().unwrap() - home.0).abs() < 1e-9);
        assert_eq!(out[1]["lat"], json!(home.0), "the takeoff stays at home");
        let leg = metres(&out[2], &out[3]);
        assert!((leg.1 - 111.32).abs() < 0.1 && leg.0.abs() < 0.1, "{leg:?}");
        let text = super::mission_change_text(&{ let mut s = summary.clone(); s["op"] = json!("move_to_home"); s });
        assert!(text.contains("item 2 (waypoint)") && text.contains("onto home"), "{text}");
    }

    #[test]
    fn a_takeoff_here_starts_at_the_first_waypoint() {
        let mut board = planned_far_away();
        board[1] = board_item(1, 22, 3, 0.0, 0.0, 30.0, 0.0);
        let items = mission_from_board(&board).unwrap();
        let (lat, lon, seq) = mission_start(&items).unwrap();
        assert_eq!(seq, 2);
        assert_eq!((lat, lon), (-35.3622, 149.1652));
        let (out, _) = mission_to_home(&items, (-35.0, 149.0)).unwrap();
        assert_eq!(out[1]["lat"], json!(0.0), "a takeoff here stays here");
        assert!((out[2]["lat"].as_f64().unwrap() + 35.0).abs() < 1e-9);
    }

    #[test]
    fn every_stored_command_and_frame_is_kept_and_others_are_refused() {
        let mut board = planned_far_away();
        board[3] = board_item(3, 93, 2, 0.0, 0.0, 0.0, 1.0);
        let items = mission_from_board(&board).unwrap();
        assert_eq!(items[3]["kind"], json!("nav_delay"));
        let mut board = planned_far_away();
        board[4]["frame"] = json!(10);
        let items = mission_from_board(&board).unwrap();
        assert_eq!(items[4]["frame"], json!("terrain"));
        let mut board = planned_far_away();
        board[4]["frame"] = json!(0);
        assert!(mission_to_home(&mission_from_board(&board).unwrap(), (-35.0, 149.0)).unwrap_err().contains("sea level"));
        let mut board = planned_far_away();
        board[3] = board_item(3, 31000, 2, 0.0, 0.0, 0.0, 1.0);
        assert!(mission_from_board(&board).unwrap_err().contains("MAV_CMD 31000"));
        assert!(mission_from_board(&[]).is_err());
    }

    #[test]
    fn a_command_of_another_vehicle_is_refused() {
        let replace = json!({ "items": [
            { "kind": "waypoint", "lat": 0, "lon": 0, "alt": 0 },
            { "kind": "vtol_takeoff", "lat": 0, "lon": 0, "alt": 20 },
            { "kind": "land", "lat": 0, "lon": 0, "alt": 0 }
        ] });
        assert!(mission_edit_plan("replace", &replace, &[], "plane", Some((-35.0, 149.0))).is_ok());
        assert!(mission_edit_plan("replace", &replace, &[], "copter", Some((-35.0, 149.0))).unwrap_err().contains("ArduPlane"));
    }

    #[test]
    fn the_safe_mode_paragraph_states_the_rule_without_a_tool_list() {
        let on = super::safe_mode_clause(true);
        let off = super::safe_mode_clause(false);
        assert!(on.contains("Every change to the connected vehicle runs at once"), "{on}");
        assert!(off.contains("Every change to the connected vehicle waits for the user's card"), "{off}");
        for name in ["set_param", "set_mode", "script_write", "mission_edit"] {
            assert!(!on.contains(name) && !off.contains(name), "{name}");
        }
    }

    #[test]
    fn mission_edits_can_wait_for_a_card() {
        let tools = tool_schema();
        let list = tools.as_array().expect("schema");
        let desc = |name: &str| list.iter().find(|tool| tool["name"] == name).and_then(|tool| tool["description"].as_str()).unwrap_or("").to_string();
        let edit = desc("mission_edit");
        assert!(edit.contains("waits for the user's card"), "{edit}");
        let kinds = list
            .iter()
            .find(|tool| tool["name"] == "mission_edit")
            .and_then(|tool| tool.pointer("/parameters/properties/items/items/properties/kind/description"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(kinds.contains("- `spline` (NAV_SPLINE_WAYPOINT): place; p1"), "common kinds come with their fields: {kinds}");
        assert!(kinds.contains("`winch` DO_WINCH"), "every stored command is listed");
        assert!(!kinds.contains("- `winch`"), "a rare kind is listed by name only");
        assert!(!desc("mission_read").is_empty());
    }
}
