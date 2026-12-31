// Tests.


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_in_a_log_row_rounds_to_four_places() {
        let ugly = round_logged(&json!(0.1f32));
        assert_eq!(ugly.to_string(), "0.1", "{ugly}");
        assert_eq!(round_logged(&json!(1.23456789_f64)).to_string(), "1.2346");
        assert_eq!(round_logged(&json!(1_500_000_u64)), json!(1_500_000));
        assert_eq!(round_logged(&json!(-0.30000004_f64)).to_string(), "-0.3");
    }

    #[test]
    fn a_stored_name_carries_the_content_hash() {
        let id = "002F00354D53501220303932/5262f54c6046823c_20260930090738_1.bin";
        let parts = stored_name_parts(id);
        assert_eq!(parts["sha256_16"], json!("5262f54c6046823c"));
        assert_eq!(parts["flight_stamp"], json!("20260930090738"));
        assert_eq!(parts["vehicle"], json!("002F00354D53501220303932"));
        assert!(parts.get("onboard_id").is_none());
        let older = stored_name_parts("5262f54c6046823c-3.bin");
        assert_eq!(older["sha256_16"], json!("5262f54c6046823c"));
        assert!(stored_name_parts("log-3.bin").get("sha256_16").is_none());
    }

    fn push_fmt(buf: &mut Vec<u8>, type_id: u8, name: &str, format: &str, labels: &str) {
        let width: usize = format.chars().map(|c| field_size(c).unwrap()).sum();
        buf.extend_from_slice(&[HEAD1, HEAD2, FMT_TYPE, type_id, (width + 3) as u8]);
        let mut name_b = [0u8; 4];
        name_b[..name.len()].copy_from_slice(name.as_bytes());
        buf.extend_from_slice(&name_b);
        let mut fmt_b = [0u8; 16];
        fmt_b[..format.len()].copy_from_slice(format.as_bytes());
        buf.extend_from_slice(&fmt_b);
        let mut lab = [0u8; 64];
        lab[..labels.len()].copy_from_slice(labels.as_bytes());
        buf.extend_from_slice(&lab);
    }

    fn push_dsf(buf: &mut Vec<u8>, type_id: u8, time: u64, dp: u32, fmn: u32) {
        buf.extend_from_slice(&[HEAD1, HEAD2, type_id]);
        buf.extend_from_slice(&time.to_le_bytes());
        buf.extend_from_slice(&dp.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&100u32.to_le_bytes());
        buf.extend_from_slice(&fmn.to_le_bytes());
        buf.extend_from_slice(&800u32.to_le_bytes());
        buf.extend_from_slice(&400u32.to_le_bytes());
    }

    #[test]
    fn dsf_reports_the_rejected_write_increase_and_the_tightest_buffer() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 170, "DSF", "QIHIIII", "TimeUS,Dp,Blk,Bytes,FMn,FMx,FAv");
        push_dsf(&mut buf, 170, 1_000_000, 2, 500);
        push_dsf(&mut buf, 170, 2_000_000, 5, 40);
        let logging = logging_of(&buf);
        assert_eq!(logging["rows"], json!(2));
        assert_eq!(logging["dp_first"], json!(2));
        assert_eq!(logging["dp_last"], json!(5));
        assert_eq!(logging["dp_increase"], json!(3));
        assert_eq!(logging["fmn_min"], json!(40));
        let note = logging["note"].as_str().unwrap();
        assert!(note.contains("It does not name which message was rejected."));
        assert!(note.contains("It does not say the storage failed."));
        assert!(!note.contains("LOG_FILE_BUFSIZE"));
    }

    #[test]
    fn a_missing_dsf_message_is_unknown_not_zero_drops() {
        let logging = logging_of(&[]);
        assert_eq!(logging["rows"], json!(0));
        assert!(logging.get("dp_increase").is_none());
        let note = logging["note"].as_str().unwrap();
        assert!(note.contains("Rejected writes are unknown."));
        assert!(note.contains("That is not a count of zero."));
    }

    #[test]
    fn a_falling_dp_counter_has_no_increase() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 170, "DSF", "QIHIIII", "TimeUS,Dp,Blk,Bytes,FMn,FMx,FAv");
        push_dsf(&mut buf, 170, 1_000_000, 5, 100);
        push_dsf(&mut buf, 170, 2_000_000, 1, 100);
        let logging = logging_of(&buf);
        assert_eq!(logging["dp_first"], json!(5));
        assert_eq!(logging["dp_last"], json!(1));
        assert!(logging["dp_increase"].is_null());
        assert!(logging["note"].as_str().unwrap().contains("the counter fell"));
    }

    #[test]
    fn decodes_fmt_and_a_sample() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qf", "TimeUS,P");
        buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
        buf.extend_from_slice(&1_000_000u64.to_le_bytes());
        buf.extend_from_slice(&0.25f32.to_le_bytes());
        let formats = parse_formats(&buf);
        assert_eq!(formats[&129].name, "RATE");
        let mut rows = Vec::new();
        let mut incomplete = false;
        walk(&buf, &formats, |fmt, _, values| {
            if fmt.name == "RATE" {
                rows.push(values.to_vec());
            }
        }, &mut incomplete);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0].as_u64(), Some(1_000_000));
        assert!((rows[0][1].as_f64().unwrap() - 0.25).abs() < 1e-6);
    }

    // Test case from Matthew Busel (ArduLoops/ArduLoops#5).
    #[test]
    fn fmt_bytes_inside_a_payload_do_not_redefine_a_type() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qf", "TimeUS,P");
        push_fmt(&mut buf, 14, "TXT", "ZZ", "A,B");
        let mut fake = Vec::new();
        push_fmt(&mut fake, 129, "BAD", "Qff", "TimeUS,X,Y");
        fake.resize(128, 0);
        buf.extend_from_slice(&[HEAD1, HEAD2, 14]);
        buf.extend_from_slice(&fake);
        buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
        buf.extend_from_slice(&1_000_000u64.to_le_bytes());
        buf.extend_from_slice(&0.25f32.to_le_bytes());
        let formats = parse_formats(&buf);
        assert_eq!(formats[&129].name, "RATE");
        let mut rates = 0;
        let mut incomplete = false;
        walk(&buf, &formats, |fmt, _, _| rates += (fmt.name == "RATE") as usize, &mut incomplete);
        assert_eq!(rates, 1);
    }

    fn push_qz(buf: &mut Vec<u8>, type_id: u8, time: u64, text: &str) {
        buf.extend_from_slice(&[HEAD1, HEAD2, type_id]);
        buf.extend_from_slice(&time.to_le_bytes());
        let mut msg = [0u8; 64];
        msg[..text.len()].copy_from_slice(text.as_bytes());
        buf.extend_from_slice(&msg);
    }

    #[test]
    fn summarizes_firmware_frame_and_duration_from_head_and_tail() {
        let mut head = Vec::new();
        push_fmt(&mut head, 160, "MSG", "QZ", "TimeUS,Message");
        push_fmt(&mut head, 161, "GPS", "QBIH", "TimeUS,Status,GMS,GWk");
        push_qz(&mut head, 160, 1_000_000, "ArduCopter V4.7.1 (dbe79216)");
        push_qz(&mut head, 160, 2_000_000, "Frame: QUAD/X");
        head.extend_from_slice(&[HEAD1, HEAD2, 161]);
        head.extend_from_slice(&3_000_000u64.to_le_bytes());
        head.push(3);
        head.extend_from_slice(&0u32.to_le_bytes());
        head.extend_from_slice(&2380u16.to_le_bytes());
        let mut tail = Vec::new();
        push_qz(&mut tail, 160, 61_000_000, "Disarmed");
        let summary = summarize_log(&head, &tail);
        assert_eq!(summary.firmware, "ArduCopter V4.7.1 (dbe79216)");
        assert_eq!(summary.frame, "QUAD/X");
        assert_eq!(summary.duration_us, 60_000_000);
        assert!(summary.start_utc.ends_with('Z'), "{}", summary.start_utc);
        push_qz(&mut head, 160, u64::MAX, "not a time");
        let bounded = summarize_log(&head, &tail);
        assert_eq!(bounded.duration_us, 60_000_000, "a TimeUS of u64::MAX is not a longer flight");
    }

    #[test]
    fn fft_finds_a_known_tone() {
        let mut samples = Vec::new();
        let rate = 100.0;
        for i in 0..256 {
            let t = i as f64 / rate;
            let y = (2.0 * std::f64::consts::PI * 10.0 * t).sin();
            samples.push(((i as f64 * 1_000_000.0 / rate) as u64, y));
        }
        let out = fft_peak(&samples, false);
        let hz = out["peak_hz"].as_f64().unwrap();
        assert!((hz - 10.0).abs() < 1.0, "{out}");
    }

    /// One gyro batch at 1 kHz whose X axis holds the given (Hz, amplitude) lines.
    fn gyro_batch_log(lines: &[(f64, f64)]) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 248, "ISBH", "QHBBHHQf", "TimeUS,N,type,instance,mul,smp_cnt,SampleUS,smp_rate");
        push_fmt(&mut buf, 249, "ISBD", "QHHaaa", "TimeUS,N,seqno,x,y,z");
        let mul = 100.0;
        let mut head = Vec::new();
        head.extend_from_slice(&0u64.to_le_bytes());
        head.extend_from_slice(&1u16.to_le_bytes());
        head.push(1);
        head.push(0);
        head.extend_from_slice(&100u16.to_le_bytes());
        head.extend_from_slice(&256u16.to_le_bytes());
        head.extend_from_slice(&0u64.to_le_bytes());
        head.extend_from_slice(&1000.0f32.to_le_bytes());
        buf.extend_from_slice(&[HEAD1, HEAD2, 248]);
        buf.extend_from_slice(&head);
        for seq in 0..8u16 {
            let mut body = Vec::new();
            body.extend_from_slice(&0u64.to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&seq.to_le_bytes());
            for axis in 0..3 {
                for k in 0..32u16 {
                    let t = (seq as f64 * 32.0 + k as f64) / 1000.0;
                    let sample: f64 = if axis == 0 { lines.iter().map(|(hz, amp)| amp * (2.0 * std::f64::consts::PI * hz * t).sin()).sum() } else { 0.0 };
                    body.extend_from_slice(&((sample * mul).round() as i16).to_le_bytes());
                }
            }
            buf.extend_from_slice(&[HEAD1, HEAD2, 249]);
            buf.extend_from_slice(&body);
        }
        buf
    }

    #[test]
    fn gyro_batch_fundamental_is_the_motor_line_under_a_louder_harmonic() {
        // The second harmonic 6 dB louder than the motor line: the line is still the fundamental.
        let out = gyro_batch_fft_bytes(&gyro_batch_log(&[(80.0, 0.2), (160.0, 0.4)]));
        assert!((out["peak_hz"].as_f64().unwrap() - 80.0).abs() < 2.0, "{out}");
        // A lone line with nothing at half its frequency stays where it is.
        let out = gyro_batch_fft_bytes(&gyro_batch_log(&[(160.0, 0.4)]));
        assert!((out["peak_hz"].as_f64().unwrap() - 160.0).abs() < 2.0, "{out}");
    }

    #[test]
    fn gyro_batch_fundamental_is_a_clear_line_far_under_its_harmonic() {
        // Two-blade propellers on a large copter: the second harmonic is 25 dB above the line of the turn (forum topic
        // 108668, where the notch belonged on 54 Hz and not on the 110 Hz peak).
        let out = gyro_batch_fft_bytes(&gyro_batch_log(&[(55.0, 0.112), (110.0, 2.0)]));
        assert!((out["peak_hz"].as_f64().unwrap() - 55.0).abs() < 3.0, "{out}");
        // A line that is not at half of the loud one is a line of its own.
        let out = gyro_batch_fft_bytes(&gyro_batch_log(&[(75.0, 0.112), (110.0, 2.0)]));
        assert!((out["peak_hz"].as_f64().unwrap() - 110.0).abs() < 3.0, "{out}");
        // The skirt of the loud line itself, with nothing at half of it.
        let out = gyro_batch_fft_bytes(&gyro_batch_log(&[(110.0, 2.0)]));
        assert!((out["peak_hz"].as_f64().unwrap() - 110.0).abs() < 3.0, "{out}");
    }

    #[test]
    fn a_slope_under_the_peak_is_not_a_line() {
        // 1/f noise under a peak: every bin is within 12 dB of a weak peak, and none of them stands out.
        let mut envelope: Vec<f64> = (0..200).map(|i| 10.0 / (i as f64 + 1.0)).collect();
        envelope[90] = 0.3;
        assert_eq!(line_under(&envelope, 90, 2, 10), None);
        assert_eq!(line_under(&envelope, 90, 3, 10), None);
        // A line at a third, 20 dB under the peak and clear of the noise around it.
        envelope.iter_mut().for_each(|v| *v = 0.01);
        envelope[90] = 1.0;
        envelope[30] = 0.1;
        assert_eq!(line_under(&envelope, 90, 3, 10), Some(30));
        // 40 dB under it is noise of the sampling, not the motors.
        envelope[30] = 0.0099;
        assert_eq!(line_under(&envelope, 90, 3, 10), None);
    }

    #[test]
    fn gyro_batch_peak_ignores_aircraft_motion() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 248, "ISBH", "QHBBHHQf", "TimeUS,N,type,instance,mul,smp_cnt,SampleUS,smp_rate");
        push_fmt(&mut buf, 249, "ISBD", "QHHaaa", "TimeUS,N,seqno,x,y,z");
        let mul = 100.0;
        let rate = 1000.0_f32;
        let count = 256u16;
        let mut head = Vec::new();
        head.extend_from_slice(&0u64.to_le_bytes());
        head.extend_from_slice(&1u16.to_le_bytes());
        head.push(1);
        head.push(0);
        head.extend_from_slice(&100u16.to_le_bytes());
        head.extend_from_slice(&count.to_le_bytes());
        head.extend_from_slice(&0u64.to_le_bytes());
        head.extend_from_slice(&rate.to_le_bytes());
        buf.extend_from_slice(&[HEAD1, HEAD2, 248]);
        buf.extend_from_slice(&head);
        for seq in 0..8u16 {
            let mut body = Vec::new();
            body.extend_from_slice(&0u64.to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&seq.to_le_bytes());
            for axis in 0..3 {
                for k in 0..32u16 {
                    let i = seq as f64 * 32.0 + k as f64;
                    let t = i / 1000.0;
                    let sample = if axis == 0 {
                        5.0 * (2.0 * std::f64::consts::PI * t).sin()
                            + 0.4 * (2.0 * std::f64::consts::PI * 80.0 * t).sin()
                            + 0.2 * (2.0 * std::f64::consts::PI * 160.0 * t).sin()
                    } else {
                        0.0
                    };
                    body.extend_from_slice(&((sample * mul).round() as i16).to_le_bytes());
                }
            }
            buf.extend_from_slice(&[HEAD1, HEAD2, 249]);
            buf.extend_from_slice(&body);
        }
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        let parm = |buf: &mut Vec<u8>, name: &str, value: f32| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            let mut bytes = [0u8; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&bytes);
            buf.extend_from_slice(&value.to_le_bytes());
        };
        parm(&mut buf, "INS_HNTCH_ENABLE", 1.0);
        parm(&mut buf, "INS_HNTCH_FREQ", 80.0);
        parm(&mut buf, "INS_HNTCH_BW", 40.0);
        parm(&mut buf, "INS_HNTCH_ATT", 40.0);
        parm(&mut buf, "INS_HNTCH_HMNCS", 1.0);
        parm(&mut buf, "INS_HNTCH_MODE", 0.0);
        let out = gyro_batch_fft_bytes(&buf);
        let hz = out["axes"][0]["peak_hz"].as_f64().unwrap();
        assert!((hz - 80.0).abs() < 2.0, "{out}");
        let second = out["harmonics"].as_array().unwrap().iter().find(|row| row["n"].as_u64() == Some(2)).unwrap();
        let db = second["db"].as_f64().unwrap();
        assert!((db + 6.0).abs() < 6.0, "{out}");
        assert_eq!(out["spectrum"].as_array().unwrap().len(), 32);
        let column = &out["spectrogram"]["columns"][0];
        assert!((column["hz"].as_f64().unwrap() - 80.0).abs() < 2.0, "{out}");
        let spectrum = picture_bytes(&buf, "spectrum", &json!({ "title": "hover", "slug": "gyro" }));
        assert_eq!(spectrum["ok"], json!(true), "{spectrum}");
        assert_eq!(spectrum["chart"]["x_label"], json!("Hz"));
        assert_eq!(spectrum["chart"]["axes"][0]["lines"][0]["name"], json!("X"));
        let lines = spectrum["chart"]["axes"][0]["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 3, "{spectrum}");
        assert_eq!(lines[1]["name"], json!("Y"));
        assert_eq!(lines[2]["name"], json!("Z"));
        let bins = lines[0]["x"].as_array().unwrap();
        assert!(bins.len() > 32, "{spectrum}");
        let loud = lines[0]["y"].as_array().unwrap().iter().filter_map(|value| value.as_f64()).fold(f64::NEG_INFINITY, f64::max);
        let quiet = lines[1]["y"].as_array().unwrap().iter().filter_map(|value| value.as_f64()).fold(f64::NEG_INFINITY, f64::max);
        // Absolute dB as WebTools shows it: the loud axis stands far above the quiet one.
        assert!(loud - quiet > 40.0, "{spectrum}");
        // The filters' gain on its own axis: deep at the 80 Hz notch, flat far from it (no low-pass in this log).
        let right = spectrum["chart"]["axes"][1]["lines"].as_array().unwrap();
        let notch = right.iter().find(|line| line["name"] == "filters").unwrap();
        // A static notch at 80 Hz with only the 1st harmonic: 80 Hz notched, 160 Hz and up not.
        let marks = right.iter().find(|line| line["name"] == "harmonic, notched").unwrap();
        assert_eq!(marks["x"][0], json!(80.0), "{marks}");
        let open = right.iter().find(|line| line["name"] == "harmonic, not notched").unwrap();
        assert_eq!(open["x"][0], json!(160.0), "{open}");
        assert_eq!(notch["dash"], json!("dot"));
        let at = |want: f64| notch["x"].as_array().unwrap().iter().zip(notch["y"].as_array().unwrap())
            .min_by(|a, b| (a.0.as_f64().unwrap() - want).abs().partial_cmp(&(b.0.as_f64().unwrap() - want).abs()).unwrap())
            .map(|(_, y)| y.as_f64().unwrap()).unwrap();
        assert!(at(80.0) < -25.0, "{notch}");
        assert!(at(300.0) > -1.0, "{notch}");
        assert_eq!(spectrum["slug"], json!("gyro"));
        let map = picture_bytes(&buf, "spectrogram", &json!({}));
        assert_eq!(map["chart"]["x_label"], json!("s"), "{map}");
        assert_eq!(map["title"], json!("spectrogram"));
        let hz = map["chart"]["heatmap"]["y"].as_array().unwrap();
        let z = map["chart"]["heatmap"]["z"].as_array().unwrap();
        assert!(hz.len() > 32, "{map}");
        assert_eq!(z.len(), hz.len());
        assert_eq!(z[0].as_array().unwrap().len(), map["chart"]["heatmap"]["x"].as_array().unwrap().len());
        let mut loud_hz = 0.0;
        let mut loud_db = -80.0;
        // Below 20 Hz is the motion the test adds: drawn, but not the 0 dB reference.
        assert!(hz[0].as_f64().unwrap() < 20.0, "{map}");
        for (row, freq) in z.iter().zip(hz.iter()).filter(|(_, freq)| freq.as_f64().unwrap() >= 20.0) {
            let db = row[0].as_f64().unwrap();
            if db > loud_db {
                loud_db = db;
                loud_hz = freq.as_f64().unwrap();
            }
        }
        assert!((loud_hz - 80.0).abs() < 8.0, "{map}");
        let top = map["chart"]["heatmap"]["z_max"].as_f64().unwrap();
        assert!(loud_db <= top && loud_db > top - 5.0, "{map}");
        assert_eq!(map["chart"]["heatmap"]["z_min"].as_f64().unwrap(), top - 50.0);
        let missing = picture_bytes(&[], "spectrum", &json!({}));
        assert_eq!(missing["ok"], json!(false));
        assert_eq!(gyro_picture("", "spectrum", &json!({}))["ok"], json!(false));
    }

    #[test]
    fn downloaded_copter_batch_peak_is_in_the_motor_band() {
        let out = gyro_batch_fft("002F00354D53501220303932/log-00003.bin");
        let error = out["error"].as_str().unwrap_or("");
        if error.contains("log not found") || error.contains("not in local storage") {
            return;
        }
        assert_eq!(out["ok"], json!(true), "{out}");
        let hz = out["peak_hz"].as_f64().unwrap();
        assert!(hz >= 20.0, "{out}");
        let spec = &out["spectrogram"];
        assert!(spec["columns"].as_array().unwrap().len() > 1, "{spec}");
        assert!(spec["hz_min"].as_f64().unwrap() <= spec["hz_max"].as_f64().unwrap());
    }

    fn rate_row(buf: &mut Vec<u8>, us: u64, desired: f32, actual: f32) {
        buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
        buf.extend_from_slice(&us.to_le_bytes());
        buf.extend_from_slice(&desired.to_le_bytes());
        buf.extend_from_slice(&actual.to_le_bytes());
    }

    #[test]
    fn track_pairs_the_overshoot_with_that_command() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        rate_row(&mut buf, 0, 0.0, 0.0);
        rate_row(&mut buf, 100_000, 50.0, 40.0);
        rate_row(&mut buf, 200_000, 100.0, 90.0);
        rate_row(&mut buf, 300_000, 100.0, 130.0);
        rate_row(&mut buf, 400_000, 20.0, 80.0);
        rate_row(&mut buf, 500_000, 0.0, 25.0);
        rate_row(&mut buf, 1_200_000, 0.0, -180.0);
        let out = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(out["actual"], json!("R"));
        assert_eq!(out["desired"], json!("RDes"));
        assert_eq!(out["past_command"]["desired"], json!(100.0));
        assert_eq!(out["past_command"]["actual"], json!(130.0));
        assert_eq!(out["past_command"]["excess"], json!(30.0));
        assert_eq!(out["release"]["actual"], json!(80.0));
        assert_eq!(out["release"]["command"], json!(100.0));
        assert_eq!(out["release"]["delay_s"], json!(0.1));
        assert_eq!(out["release"]["crossings"], json!(0));
        assert_eq!(out["max_abs_desired"], json!(100.0));
        assert_eq!(out["active_count"], json!(3));
        assert_eq!(out["active_error_rms"], json!(19.1));
        assert_eq!(out["peak_error"]["actual"], json!(-180.0));
        assert_eq!(out["peak_error"]["opposite_sign"], json!(false));
        assert!(out["step"].is_null(), "{out}");
        let missing = track_bytes(&buf, "RATE", "Y", None, None);
        assert!(missing["error"].as_str().unwrap().contains("actual column"));
    }

    #[test]
    fn a_small_tracking_error_is_not_rounded_to_zero() {
        assert_eq!(super::round_meas(0.034), 0.034);
        assert_eq!(super::round_meas(19.14), 19.1);
    }

    fn sample_row(buf: &mut Vec<u8>, type_id: u8, us: u64, values: &[f32]) {
        buf.extend_from_slice(&[HEAD1, HEAD2, type_id]);
        buf.extend_from_slice(&us.to_le_bytes());
        for value in values {
            buf.extend_from_slice(&value.to_le_bytes());
        }
    }

    #[test]
    fn track_pairs_angle_height_and_the_shaped_target() {
        let mut attitude = Vec::new();
        push_fmt(&mut attitude, 129, "ATT", "Qff", "TimeUS,DesRoll,Roll");
        sample_row(&mut attitude, 129, 0, &[10.0, 8.0]);
        let roll = track_bytes(&attitude, "ATT", "Roll", None, None);
        assert_eq!(roll["actual"], json!("Roll"));
        assert_eq!(roll["desired"], json!("DesRoll"));
        let from_desired = track_bytes(&attitude, "ATT", "DesRoll", None, None);
        assert_eq!(from_desired["actual"], json!("Roll"));

        let mut down = Vec::new();
        push_fmt(&mut down, 130, "PSCD", "Qffffff", "TimeUS,DPD,TPD,PD,DVD,TVD,VD");
        sample_row(&mut down, 130, 0, &[-1.0, -1.2, -1.1, 0.2, 0.3, 0.25]);
        let position = track_bytes(&down, "PSCD", "PD", None, None);
        assert_eq!(position["desired"], json!("TPD"));
        let velocity = track_bytes(&down, "PSCD", "VD", None, None);
        assert_eq!(velocity["desired"], json!("TVD"));

        let mut climb = Vec::new();
        push_fmt(&mut climb, 131, "CTUN", "Qfff", "TimeUS,DAlt,Alt,TAlt");
        sample_row(&mut climb, 131, 0, &[20.0, 19.0, 18.0]);
        let altitude = track_bytes(&climb, "CTUN", "Alt", None, None);
        assert_eq!(altitude["desired"], json!("DAlt"));

        let mut tecs = Vec::new();
        push_fmt(&mut tecs, 132, "TECS", "Qff", "TimeUS,h,hdem");
        sample_row(&mut tecs, 132, 0, &[100.0, 110.0]);
        let height = track_bytes(&tecs, "TECS", "h", None, None);
        assert_eq!(height["actual"], json!("h"));
        assert_eq!(height["desired"], json!("hdem"));

        let mut pid = Vec::new();
        push_fmt(&mut pid, 133, "PIDR", "Qffff", "TimeUS,Tar,Act,FF,DFF");
        sample_row(&mut pid, 133, 0, &[1.0, 1.1, 0.2, 0.3]);
        let feedforward = track_bytes(&pid, "PIDR", "FF", None, None);
        assert!(feedforward["error"].as_str().unwrap().contains("actual column"));
        let act = track_bytes(&pid, "PIDR", "Act", None, None);
        assert_eq!(act["desired"], json!("Tar"));
    }

    #[test]
    fn track_uses_the_short_arc_on_a_heading() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "ANG", "Qff", "TimeUS,DesYaw,Yaw");
        sample_row(&mut buf, 129, 0, &[10.0, 11.0]);
        sample_row(&mut buf, 129, 100_000, &[0.1, 359.5]);
        sample_row(&mut buf, 129, 200_000, &[10.0, 12.0]);
        let out = track_bytes(&buf, "ANG", "Yaw", None, None);
        assert_eq!(out["circular"], json!(true));
        assert_eq!(out["wrapped_samples"], json!(1));
        assert!(out["error_rms"].as_f64().unwrap() < 2.0, "{out}");
        assert!(out["peak_error"]["error"].as_f64().unwrap().abs() <= 2.0, "{out}");

        let mut rate = Vec::new();
        push_fmt(&mut rate, 130, "RATE", "Qfff", "TimeUS,RDes,R,P");
        sample_row(&mut rate, 130, 0, &[0.0, 0.0, 40.0]);
        sample_row(&mut rate, 130, 100_000, &[100.0, 140.0, 55.0]);
        let roll = track_bytes(&rate, "RATE", "R", None, None);
        assert_eq!(roll["circular"], json!(false));
        assert!(roll["past_command"]["excess"].as_f64().unwrap() > 0.0, "{roll}");
        assert!(roll["past_command"].get("p").is_none(), "{roll}");
    }

    #[test]
    fn step_on_the_search_edge_is_not_a_frequency() {
        let mut rows = Vec::new();
        for i in 0..20 {
            let desired = if i == 0 { 0.0 } else { 20.0 };
            rows.push(TrackRow { us: i * 20_000, desired, actual: desired, p: None, i: None, d: None, ff: None, dmod: None, output: None });
        }
        assert!(step_of(&rows).is_null());
    }

    #[test]
    fn track_keeps_the_d_term_on_that_row() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 130, "PIDR", "Qffffff", "TimeUS,Tar,Act,P,I,D,FF");
        for (us, tar, act, p, i, d, ff) in [
            (0u64, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.5f32, 0.0f32),
            (100_000, 50.0, 40.0, 0.01, 0.01, 0.01, 0.01),
            (200_000, 100.0, 90.0, 0.01, 0.01, 0.01, 0.01),
            (300_000, 100.0, 140.0, 0.11, 0.02, 0.22, 0.03),
            (400_000, 10.0, 30.0, 0.04, 0.04, 0.05, 0.04),
        ] {
            buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
            buf.extend_from_slice(&us.to_le_bytes());
            buf.extend_from_slice(&tar.to_le_bytes());
            buf.extend_from_slice(&act.to_le_bytes());
            buf.extend_from_slice(&p.to_le_bytes());
            buf.extend_from_slice(&i.to_le_bytes());
            buf.extend_from_slice(&d.to_le_bytes());
            buf.extend_from_slice(&ff.to_le_bytes());
        }
        let out = track_bytes(&buf, "PIDR", "Act", None, None);
        assert_eq!(out["past_command"]["excess"], json!(40.0));
        assert_eq!(out["past_command"]["p"], json!(0.11));
        assert_eq!(out["past_command"]["i"], json!(0.02));
        assert_eq!(out["past_command"]["d"], json!(0.22));
        assert_eq!(out["past_command"]["ff"], json!(0.03));
        assert_eq!(out["release"]["d"], json!(0.05));
    }

    #[test]
    fn track_marks_a_sign_change_and_counts_crossings() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        for (us, desired, actual) in [
            (0u64, 0.0f32, 0.0f32),
            (100_000, 40.0, 5.0),
            (200_000, 100.0, -40.0),
            (300_000, 10.0, 30.0),
            (400_000, 0.0, -5.0),
            (500_000, 0.0, 8.0),
            (900_000, 0.0, 1.0),
        ] {
            rate_row(&mut buf, us, desired, actual);
        }
        let out = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(out["peak_error"]["desired"], json!(100.0));
        assert_eq!(out["peak_error"]["actual"], json!(-40.0));
        assert_eq!(out["peak_error"]["opposite_sign"], json!(true));
        assert_eq!(out["past_command"], json!(null));
        assert_eq!(out["sides"]["active_count"], json!(2), "{out}");
        assert_eq!(out["sides"]["beyond"]["count"], json!(0), "{out}");
        assert_eq!(out["sides"]["short"]["mean"], json!(35.0), "{out}");
        assert_eq!(out["sides"]["short"]["share"], json!(0.5), "{out}");
        assert_eq!(out["release"]["actual"], json!(30.0));
        assert_eq!(out["release"]["delay_s"], json!(null));
        assert_eq!(out["release"]["crossings"], json!(2));
        assert_eq!(out["active_count"], json!(2));
        assert_eq!(out["active_error_rms"], json!(102.0));
    }

    #[test]
    fn track_fits_a_held_command() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        let wn = 2.0 * std::f64::consts::PI * 5.0;
        for i in 0..40 {
            let t = i as f64 * 0.02;
            let desired = if i == 0 { 0.0 } else { 100.0 };
            let actual = if i == 0 { 0.0 } else { 100.0 * step_model(t - 0.02, 0.5, wn) };
            rate_row(&mut buf, (t * 1_000_000.0) as u64, desired, actual as f32);
        }
        let out = track_bytes(&buf, "RATE", "R", None, None);
        let zeta = out["step"]["zeta"].as_f64().expect(&out.to_string());
        let wn_hz = out["step"]["wn_hz"].as_f64().unwrap();
        assert!((zeta - 0.5).abs() < 0.2, "{out}");
        assert!((wn_hz - 5.0).abs() < 1.5, "{out}");
        assert_eq!(out["hold_count"], json!(1), "{out}");
        assert_eq!(out["holds"][0]["command"], json!(100.0), "{out}");
        assert_eq!(out["holds"][0]["from"], json!(0.0), "{out}");
        assert_eq!(out["holds"][0]["reached"], json!(true), "{out}");
        assert!(out["holds"][0]["zeta"].is_null(), "{out}");
    }

    #[test]
    fn holds_keep_each_settled_change() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        let mut us = 0u64;
        for _ in 0..8 {
            rate_row(&mut buf, us, 0.0, 0.0);
            us += 50_000;
        }
        for _ in 0..8 {
            rate_row(&mut buf, us, 10.0, 16.0);
            us += 50_000;
        }
        let over = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(over["hold_count"], json!(1), "{over}");
        assert_eq!(over["holds"][0]["from"], json!(0.0), "{over}");
        assert_eq!(over["holds"][0]["command"], json!(10.0), "{over}");
        assert_eq!(over["holds"][0]["overshoot"], json!(6.0), "{over}");
        assert_eq!(over["sides"]["beyond"]["mean"], json!(6.0), "{over}");
        assert_eq!(over["sides"]["beyond"]["share"], json!(1.0), "{over}");
        assert!(over["sides"]["short"]["mean"].is_null(), "{over}");
        assert_eq!(over["holds"][0]["reached"], json!(true), "{over}");
        assert!((over["holds"][0]["hold_s"].as_f64().unwrap() - 0.35).abs() < 0.001, "{over}");

        let mut flat = Vec::new();
        push_fmt(&mut flat, 129, "RATE", "Qff", "TimeUS,RDes,R");
        us = 0;
        for i in 0..30 {
            rate_row(&mut flat, us, i as f32, i as f32);
            us += 50_000;
        }
        let ramp = track_bytes(&flat, "RATE", "R", None, None);
        assert_eq!(ramp["hold_count"], json!(0), "{ramp}");
        assert!(ramp["holds"].as_array().unwrap().is_empty(), "{ramp}");
        assert_eq!(ramp["sides"]["beyond"]["count"], json!(0), "{ramp}");
        assert_eq!(ramp["sides"]["short"]["count"], json!(0), "{ramp}");
        assert!(ramp["sides"]["beyond"]["mean"].is_null(), "{ramp}");

        let mut missed = Vec::new();
        push_fmt(&mut missed, 129, "RATE", "Qff", "TimeUS,RDes,R");
        us = 0;
        for _ in 0..8 {
            rate_row(&mut missed, us, 0.0, 0.0);
            us += 50_000;
        }
        for _ in 0..8 {
            rate_row(&mut missed, us, 10.0, 1.0);
            us += 50_000;
        }
        let short = track_bytes(&missed, "RATE", "R", None, None);
        assert_eq!(short["holds"][0]["reached"], json!(false), "{short}");
        assert_eq!(short["holds"][0]["overshoot"], json!(0.0), "{short}");

        let mut many = Vec::new();
        push_fmt(&mut many, 129, "RATE", "Qff", "TimeUS,RDes,R");
        us = 0;
        let mut level = 0.0f32;
        rate_row(&mut many, us, level, level);
        us += 50_000;
        for _ in 0..7 {
            rate_row(&mut many, us, level, level);
            us += 50_000;
        }
        for (k, samples) in (4usize..=15).enumerate() {
            level = ((k + 1) * 10) as f32;
            for _ in 0..samples {
                rate_row(&mut many, us, level, level);
                us += 50_000;
            }
        }
        for step in [200.0f32, 280.0, 360.0, 440.0, 520.0] {
            rate_row(&mut many, us, step, step);
            us += 50_000;
        }
        for _ in 0..20 {
            rate_row(&mut many, us, 600.0, 600.0);
            us += 50_000;
        }
        let listed = track_bytes(&many, "RATE", "R", None, None);
        assert_eq!(listed["hold_count"], json!(13), "{listed}");
        let commands: Vec<f64> = listed["holds"].as_array().unwrap().iter().map(|entry| entry["command"].as_f64().unwrap()).collect();
        assert_eq!(commands.len(), 10, "{listed}");
        assert!(!commands.contains(&20.0), "{listed}");
        assert!(!commands.contains(&30.0), "{listed}");
        assert!(!commands.contains(&600.0), "{listed}");
        assert_eq!(commands, vec![10.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0], "{listed}");
    }

    #[test]
    fn sides_split_past_and_short_without_the_opposite_sign() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        for (us, desired, actual) in [
            (0u64, 10.0f32, 80.0),
            (100_000, 100.0, 140.0),
            (200_000, 100.0, 160.0),
            (300_000, 80.0, 50.0),
            (400_000, 40.0, -10.0),
            (500_000, 100.0, 100.0),
            (600_000, 0.0, 0.0),
        ] {
            rate_row(&mut buf, us, desired, actual);
        }
        let out = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(out["actual"], json!("R"), "{out}");
        assert_eq!(out["desired"], json!("RDes"), "{out}");
        assert_eq!(out["sides"]["active_count"], json!(5), "{out}");
        assert_eq!(out["sides"]["beyond"]["count"], json!(2), "{out}");
        assert_eq!(out["sides"]["beyond"]["share"], json!(0.4), "{out}");
        assert_eq!(out["sides"]["beyond"]["mean"], json!(50.0), "{out}");
        assert_eq!(out["sides"]["beyond"]["p95"], json!(60.0), "{out}");
        assert_eq!(out["sides"]["short"]["count"], json!(1), "{out}");
        assert_eq!(out["sides"]["short"]["share"], json!(0.2), "{out}");
        assert_eq!(out["sides"]["short"]["mean"], json!(30.0), "{out}");
        assert_eq!(out["sides"]["short"]["p95"], json!(30.0), "{out}");
    }

    #[test]
    fn a_heading_is_not_split_into_sides() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "ANG", "Qff", "TimeUS,DesYaw,Yaw");
        for (us, desired, actual) in [(0u64, 20.0f32, 10.0), (100_000, 40.0, 80.0), (200_000, 10.0, 20.0)] {
            sample_row(&mut buf, 129, us, &[desired, actual]);
        }
        let yaw = track_bytes(&buf, "ANG", "Yaw", None, None);
        assert_eq!(yaw["circular"], json!(true), "{yaw}");
        assert!(yaw["sides"].is_null(), "{yaw}");

        let mut rate = Vec::new();
        push_fmt(&mut rate, 129, "RATE", "Qff", "TimeUS,RDes,R");
        for (us, desired, actual) in [(0u64, 20.0f32, 10.0), (100_000, 40.0, 80.0), (200_000, 10.0, 20.0)] {
            rate_row(&mut rate, us, desired, actual);
        }
        let linear = track_bytes(&rate, "RATE", "R", None, None);
        assert_eq!(linear["sides"]["beyond"]["mean"], json!(25.0), "{linear}");
        assert_eq!(linear["sides"]["beyond"]["p95"], json!(40.0), "{linear}");
        assert_eq!(linear["sides"]["beyond"]["share"], json!(0.667), "{linear}");
        assert_eq!(linear["sides"]["short"]["mean"], json!(10.0), "{linear}");
        assert_eq!(linear["sides"]["short"]["share"], json!(0.333), "{linear}");
    }

    #[test]
    fn frf_measures_a_delay() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        // A command that holds for a pseudo-random time, and the same series five samples later.
        let mut seed = 4321u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f64 / (1u32 << 24) as f64
        };
        let (mut level, mut hold) = (0.0f64, 0usize);
        let mut past = std::collections::VecDeque::from(vec![0.0f64; 5]);
        for i in 0..3000u64 {
            if hold == 0 {
                level = (next() - 0.5) * 60.0;
                hold = 3 + (next() * 20.0) as usize;
            }
            hold -= 1;
            past.push_back(level);
            let actual = past.pop_front().unwrap();
            rate_row(&mut buf, i * 10_000, level as f32, actual as f32);
        }
        let out = frf_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert!(out["not_measured"].is_null(), "{out}");
        let delay = out["group_delay_s"].as_f64().expect(&out.to_string());
        assert!((delay - 0.05).abs() < 0.03, "{out}");
        let bins = out["bins"].as_array().unwrap();
        let near = bins.iter().min_by(|a, b| {
            let da = (a["hz"].as_f64().unwrap() - 5.0).abs();
            let db = (b["hz"].as_f64().unwrap() - 5.0).abs();
            da.partial_cmp(&db).unwrap()
        }).unwrap();
        assert!(near["coherence"].as_f64().unwrap() > 0.4, "{near}");
        assert!(near["gain_db"].as_f64().unwrap().abs() < 8.0, "{near}");
    }

    #[test]
    fn a_line_that_moves_is_not_a_line_that_stays() {
        let points: Vec<RidgePoint> = (0..6).map(|i| RidgePoint {
            time_us: i * 1_000_000,
            hz: 80.0 + i as f64 * 12.0,
            amp: 10.0,
            more: [(50.0, 8.0), (0.0, 0.0)],
        }).collect();
        let refs: Vec<&RidgePoint> = points.iter().collect();
        let throttle: Vec<(u64, f64)> = (0..6).map(|i| (i * 1_000_000, 0.2 + i as f64 * 0.1)).collect();
        let lines = spectrum_lines(&refs, &throttle);
        let moving = lines.iter().find(|line| line["follows_throttle"] == json!(true)).expect(&format!("{lines:?}"));
        let fixed = lines.iter().find(|line| line["follows_throttle"] == json!(false)).expect(&format!("{lines:?}"));
        assert!(moving["hz_high"].as_f64().unwrap() > moving["hz_low"].as_f64().unwrap() + 20.0, "{moving}");
        assert!((fixed["hz"].as_f64().unwrap() - 50.0).abs() < 5.0, "{fixed}");
    }

    #[test]
    fn downloaded_rate_track_pairs_each_sample() {
        let roll = compute("002F00354D53501220303932/log-00006.bin", "RATE", "R", "track", Some(20_000_000), Some(100_000_000));
        let error = roll["error"].as_str().unwrap_or("");
        if error.contains("log not found") || error.contains("not in local storage") || error.contains("No such file") {
            return;
        }
        assert_eq!(roll["ok"], json!(true), "{roll}");
        assert!(roll["past_command"]["desired"].is_number(), "{roll}");
        assert!(roll["past_command"]["actual"].is_number(), "{roll}");
        assert!(roll["release"]["actual"].is_number() || roll["release"].is_null(), "{roll}");
    }

    #[test]
    fn tracking_keeps_the_highest_frequency_off_the_highest_throttle() {
        let columns = vec![
            json!({"db": 0.0, "hz": 100.0, "t_s": 1.0, "throttle": 0.2}),
            json!({"db": -1.0, "hz": 200.0, "t_s": 2.0, "throttle": 0.4}),
            json!({"db": -2.0, "hz": 150.0, "t_s": 3.0, "throttle": 0.6}),
            json!({"db": -40.0, "hz": 20.0, "t_s": 0.0, "throttle": 0.0}),
        ];
        let tracking = tracking_of(&columns);
        assert_eq!(tracking["loud_columns"], json!(3));
        assert_eq!(tracking["lowest_hz"]["hz"], json!(100.0));
        assert_eq!(tracking["lowest_hz"]["throttle"], json!(0.2));
        assert_eq!(tracking["highest_hz"]["throttle"], json!(0.4));
        assert_eq!(tracking["at_max_throttle"]["hz"], json!(150.0));
        assert_eq!(tracking["at_max_throttle"]["throttle"], json!(0.6));
        assert!(tracking["throttle_hz_r"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn missing_message_names_the_argument() {
        let out = compute("unused", "", "GyrX", "fft", None, None);
        let error = out["error"].as_str().unwrap();
        assert!(error.contains("message is required"));
        assert!(!error.contains("GyrX"));
    }

    #[test]
    fn gps_week_is_a_utc_date() {
        assert_eq!(unix_rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(gps_rfc3339(2288, 252_818_000).as_deref(), Some("2023-11-14T22:13:20Z"));
        assert_eq!(onboard_id("002F/log-00032.bin"), Some(32));
        assert_eq!(onboard_id("002F/0123456789abcdef-6.bin"), Some(6));
        assert_eq!(onboard_id("002F/0123456789abcdef_20231114221320_6.bin"), Some(6));
        assert!(is_stored_copy("002F/094d906674953735_20260929185818_3.bin", 8_449_246, 3, 8_449_246));
        assert!(!is_stored_copy("002F/094d906674953735_20260929185818_3.bin", 8_449_246, 3, 5_000_000));
        assert!(!is_stored_copy("002F/094d906674953735_20260929185818_3.bin", 0, 3, 0));
        let named = downloaded_log_name(6, b"same", 1_700_000_000);
        assert!(named.ends_with("_20231114221320_6.bin"), "{named}");
        assert_eq!(named, downloaded_log_name(6, b"same", 1_700_000_000));
        assert_ne!(named, downloaded_log_name(6, b"other", 1_700_000_000));
        let foreign = import_log(b"not a log", "flight.bin").unwrap_err();
        assert_eq!(foreign, "This file is not a DataFlash log.");
        let mut named_log = Vec::new();
        push_fmt(&mut named_log, 160, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut named_log, 160, 1, "JHEM_JHEF405 002F0035 4D535012 20303932");
        assert_eq!(vehicle_dir(&named_log), "002F00354D53501220303932");
        let mut unnamed = Vec::new();
        push_fmt(&mut unnamed, 160, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut unnamed, 160, 1, "ArduCopter V4.7.1");
        assert_eq!(vehicle_dir(&unnamed), "imported");
        let mut late = Vec::new();
        push_fmt(&mut late, 160, "MSG", "QZ", "TimeUS,Message");
        for n in 0..2000 {
            push_qz(&mut late, 160, n, "PreArm: waiting");
        }
        push_qz(&mut late, 160, 2001, "JHEM_JHEF405 002F0035 4D535012 20303932");
        assert_eq!(vehicle_dir(&late), "002F00354D53501220303932");
    }

    #[test]
    fn imported_logs_keep_the_file_name() {
        assert_eq!(imported_stem("00000045.BIN").as_deref(), Some("00000045"));
        assert_eq!(imported_stem(r"C:\logs\політ 1.bin").as_deref(), Some("політ_1"));
        assert_eq!(imported_stem("a/b:c?.bin").as_deref(), Some("b_c"));
        assert_eq!(imported_stem("flight.tlog.bin").as_deref(), Some("flight.tlog"));
        assert_eq!(imported_stem("").as_deref(), None);
        assert_eq!(imported_stem("....bin").as_deref(), None);
        let parts = stored_name_parts("imported/0123456789abcdef_00000045.bin");
        assert_eq!(parts["sha256_16"], "0123456789abcdef");
        assert_eq!(parts["original_name"], "00000045.bin");
        let auto = stored_name_parts("002F/0123456789abcdef_20231114221320_6.bin");
        assert_eq!(auto["flight_stamp"], "20231114221320");
        assert!(auto.get("original_name").is_none());
    }

    #[test]
    fn first_gps_time_stops_at_the_fix() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 130, "GPS", "QBIH", "TimeUS,Status,GMS,GWk");
        buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
        buf.extend_from_slice(&1u64.to_le_bytes());
        buf.push(3);
        buf.extend_from_slice(&252_818_000u32.to_le_bytes());
        buf.extend_from_slice(&2288u16.to_le_bytes());
        assert_eq!(first_flight_utc(&buf).as_deref(), Some("2023-11-14T22:13:20Z"));
        let named = downloaded_log_name(2, &buf, 1_600_000_000);
        assert!(named.ends_with("_20231114221320_2.bin"), "{named}");
    }

    fn plain_row(us: u64, desired: f64, actual: f64) -> TrackRow {
        TrackRow { us, desired, actual, p: None, i: None, d: None, ff: None, dmod: None, output: None }
    }

    #[test]
    fn phases_keep_repeated_modes_as_separate_stretches() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "MODE", "Qf", "TimeUS,ModeNum");
        push_fmt(&mut buf, 130, "ARM", "Qf", "TimeUS,ArmState");
        push_fmt(&mut buf, 131, "RATE", "Qf", "TimeUS,R");
        sample_row(&mut buf, 130, 10_000_000, &[1.0]);
        sample_row(&mut buf, 129, 10_000_000, &[2.0]);
        sample_row(&mut buf, 129, 20_000_000, &[22.0]);
        sample_row(&mut buf, 129, 25_000_000, &[2.0]);
        sample_row(&mut buf, 130, 30_000_000, &[0.0]);
        sample_row(&mut buf, 131, 31_000_000, &[0.0]);
        let (modes, armed) = flight_intervals(&buf);
        let modes = modes.as_array().unwrap();
        let armed = armed.as_array().unwrap();
        assert_eq!(modes.len(), 3);
        assert_eq!(modes[0]["state"], json!(2));
        assert_eq!(modes[0]["end_us"], json!(20_000_000));
        assert_eq!(modes[1]["state"], json!(22));
        assert_eq!(modes[2]["start_us"], json!(25_000_000));
        assert_eq!(modes[2]["end_us"], json!(31_000_000));
        assert_eq!(armed[0]["state"], json!(1));
        assert_eq!(armed[0]["end_us"], json!(30_000_000));
        assert_eq!(armed[1]["state"], json!(0));
        assert_eq!(armed[1]["end_us"], json!(31_000_000));
    }

    #[test]
    fn delay_zero_means_actual_was_already_there() {
        let already = vec![plain_row(0, 0.0, 80.0), plain_row(100_000, 100.0, 90.0)];
        let (delay, at_half) = step_delay_s(&already, &already[1]);
        assert!(delay.is_none());
        assert!(at_half);
        let rose = vec![plain_row(0, 0.0, 0.0), plain_row(100_000, 100.0, 10.0), plain_row(200_000, 100.0, 60.0)];
        let (delay, at_half) = step_delay_s(&rose, &rose[1]);
        assert_eq!(delay, Some(0.1));
        assert!(!at_half);
    }

    #[test]
    fn release_span_shows_one_move_beside_the_sign_count() {
        let rows = vec![
            plain_row(0, 0.0, 0.0),
            plain_row(100_000, 100.0, 50.0),
            plain_row(200_000, 0.5, 0.9),
            plain_row(300_000, 0.3, 0.6),
            plain_row(400_000, 0.1, 0.4),
            plain_row(500_000, -0.1, 0.0),
            plain_row(600_000, -0.4, -0.8),
        ];
        let motion = release_motion(&rows, &rows[1], false);
        assert_eq!(motion.actual_from, 0.9);
        assert_eq!(motion.actual_to, -0.8);
        assert_eq!(motion.crossings, 1);
        assert!((motion.error_span - 0.8).abs() < 0.05, "{}", motion.error_span);
    }

    #[test]
    fn track_reports_the_body_of_the_error_and_the_pid_terms() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 130, "PIDR", "Qfffffff", "TimeUS,Tar,Act,P,I,D,FF,Dmod");
        for (i, (tar, act)) in [(0.0f32, 0.0f32), (1.0, 2.0), (2.0, 4.0), (3.0, 6.0), (4.0, 8.0)].iter().enumerate() {
            buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
            buf.extend_from_slice(&(i as u64 * 100_000).to_le_bytes());
            for value in [*tar, *act, 0.1, 0.01, 0.1, 0.02, 1.0] {
                buf.extend_from_slice(&value.to_le_bytes());
            }
        }
        let out = track_bytes(&buf, "PIDR", "Act", None, None);
        assert_eq!(out["error_p95"], json!(4.0), "{out}");
        assert_eq!(out["corr"], json!(1.0), "{out}");
        assert_eq!(out["spread"], json!(2.0), "{out}");
        assert_eq!(out["sample_hz"], json!(10.0), "{out}");
        assert_eq!(out["p_rms"], json!(0.1), "{out}");
        assert_eq!(out["p_share"], json!(0.488), "{out}");
        assert_eq!(out["i_share"], json!(0.005), "{out}");
        assert_eq!(out["d_share"], json!(0.488), "{out}");
        assert_eq!(out["ff_share"], json!(0.020), "{out}");
        assert!(out["error_peak_hz"].is_null(), "{out}");
        assert_eq!(out["dmod_min"], json!(1.0), "{out}");

        let mut yaw = Vec::new();
        push_fmt(&mut yaw, 131, "ANG", "Qff", "TimeUS,DesYaw,Yaw");
        sample_row(&mut yaw, 131, 0, &[10.0, 350.0]);
        sample_row(&mut yaw, 131, 100_000, &[20.0, 30.0]);
        let heading = track_bytes(&yaw, "ANG", "Yaw", None, None);
        assert!(heading["corr"].is_null(), "{heading}");
        assert!(heading["spread"].is_null(), "{heading}");
    }

    #[test]
    fn track_names_a_tone_in_the_error() {
        let rows: Vec<TrackRow> = (0..64).map(|i| {
            let t = i as f64 * 0.01;
            plain_row(i * 10_000, 0.0, (2.0 * std::f64::consts::PI * 5.0 * t).sin())
        }).collect();
        let out = track_rows(&rows, false);
        let hz = out["error_peak_hz"].as_f64().expect(&out.to_string());
        let share = out["error_peak_share"].as_f64().expect(&out.to_string());
        assert!((hz - 5.0).abs() < 1.0, "{out}");
        assert!(share > 0.15, "{out}");
        assert!(out["p_share"].is_null(), "{out}");
    }

    #[test]
    fn parm_rows_are_the_value_recorded_in_the_file() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        let row = |buf: &mut Vec<u8>, us: u64, name: &str, value: f32| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&us.to_le_bytes());
            let mut bytes = [0u8; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&bytes);
            buf.extend_from_slice(&value.to_le_bytes());
        };
        row(&mut buf, 0, "ATC_RAT_RLL_P", 0.5);
        row(&mut buf, 1_000_000, "ATC_RAT_RLL_P", 0.25);
        let out = parm_bytes(&buf, &["ATC_RAT_RLL_P".into(), "ATC_RAT_YAW_P".into()], false);
        let params = out["params"].as_array().unwrap();
        assert_eq!(params[0]["value"], json!(0.25));
        assert_eq!(params[0]["first"], json!(0.5));
        assert!(params[0]["default"].is_null(), "this log wrote no default: {out}");
        assert_eq!(params[1]["known"], json!(false));
        assert_eq!(parm_bytes(&buf, &[], true)["ok"], json!(false), "no default to compare with");
    }

    #[test]
    fn parm_rows_off_their_default_are_listed_by_pattern() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNff", "TimeUS,Name,Value,Default");
        let row = |buf: &mut Vec<u8>, name: &str, value: f32, default: f32| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            let mut bytes = [0u8; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&bytes);
            buf.extend_from_slice(&value.to_le_bytes());
            buf.extend_from_slice(&default.to_le_bytes());
        };
        row(&mut buf, "ATC_INPUT_TC", 0.25, 0.15);
        row(&mut buf, "ATC_RATE_R_MAX", 60.0, 0.0);
        row(&mut buf, "ATC_ANG_RLL_P", 4.5, 4.5);
        row(&mut buf, "LOIT_SPEED_MS", 5.0, 12.5);
        let names = |out: &Value| -> Vec<String> {
            out["params"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
        };
        let out = parm_bytes(&buf, &["atc_*".into()], false);
        assert_eq!(names(&out), ["ATC_ANG_RLL_P", "ATC_INPUT_TC", "ATC_RATE_R_MAX"], "{out}");
        assert!(out["params"][0]["off_default"].is_null(), "{out}");
        assert_eq!(out["params"][1]["off_default"], json!(true), "{out}");
        assert!((out["params"][1]["default"].as_f64().unwrap() - 0.15).abs() < 1e-6, "{out}");
        let out = parm_bytes(&buf, &["ATC_*".into()], true);
        assert_eq!(names(&out), ["ATC_INPUT_TC", "ATC_RATE_R_MAX"], "{out}");
        // Asking for one name also says which other settings of that group were changed.
        let out = parm_bytes(&buf, &["ATC_INPUT_TC".into(), "ATC_ACCEL_R_MAX".into()], false);
        assert_eq!(out["also_off_default"], json!([{ "name": "ATC_RATE_R_MAX", "value": 60.0, "default": 0.0 }]), "{out}");
        let out = parm_bytes(&buf, &[], true);
        assert_eq!(names(&out), ["ATC_INPUT_TC", "ATC_RATE_R_MAX", "LOIT_SPEED_MS"], "{out}");
        let out = parm_bytes(&buf, &["PSC_*".into(), "*_MAX".into()], false);
        assert_eq!(out["params"][0], json!({ "name": "PSC_*", "known": false }), "{out}");
        assert_eq!(out["params"][1]["name"], json!("ATC_RATE_R_MAX"), "{out}");
    }

    #[test]
    fn track_lag_is_the_shift_of_the_interval_and_output_is_its_own_peak() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 130, "RATE", "Qfff", "TimeUS,RDes,R,ROut");
        for i in 0..20 {
            let desired = i as f32;
            let actual = if i < 2 { 0.0 } else { (i - 2) as f32 };
            buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
            buf.extend_from_slice(&(i as u64 * 50_000).to_le_bytes());
            for value in [desired, actual, 1.0f32] {
                buf.extend_from_slice(&value.to_le_bytes());
            }
        }
        let out = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(out["lag_s"], json!(0.1), "{out}");
        assert_eq!(out["output_abs_max"], json!(1.0), "{out}");
        assert_eq!(out["output_at_peak"], json!(1.0), "{out}");
    }

    #[test]
    fn track_states_the_unit_the_log_recorded() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 117, "UNIT", "QbZ", "TimeUS,Id,Label");
        push_fmt(&mut buf, 116, "FMTU", "QBNN", "TimeUS,FmtType,UnitIds,MultIds");
        push_fmt(&mut buf, 130, "RATE", "Qff", "TimeUS,RDes,R");
        push_fmt(&mut buf, 131, "PIDR", "Qff", "TimeUS,Tar,Act");
        let mut unit = |id: i8, label: &str| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 117]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            buf.push(id as u8);
            let mut text = [0u8; 64];
            text[..label.len()].copy_from_slice(label.as_bytes());
            buf.extend_from_slice(&text);
        };
        unit(b's' as i8, "s");
        unit(b'k' as i8, "deg/s");
        let mut fmtu = |type_id: u8, codes: &str| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 116]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            buf.push(type_id);
            let mut ids = [0u8; 16];
            ids[..codes.len()].copy_from_slice(codes.as_bytes());
            buf.extend_from_slice(&ids);
            buf.extend_from_slice(&[0u8; 16]);
        };
        fmtu(130, "skk");
        fmtu(131, "s--");
        for i in 0..2 {
            buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
            buf.extend_from_slice(&(i as u64 * 100_000).to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&[HEAD1, HEAD2, 131]);
            buf.extend_from_slice(&(i as u64 * 100_000).to_le_bytes());
            buf.extend_from_slice(&0.4f32.to_le_bytes());
            buf.extend_from_slice(&0.4f32.to_le_bytes());
        }
        let rate = track_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(rate["actual_unit"], json!("deg/s"), "{rate}");
        assert_eq!(rate["desired_unit"], json!("deg/s"), "{rate}");
        let pid = track_bytes(&buf, "PIDR", "Act", None, None);
        assert!(pid["actual_unit"].is_null(), "{pid}");
        assert!(pid["desired_unit"].is_null(), "{pid}");
        assert!((pid["error_rms"].as_f64().unwrap() - 0.0).abs() < 1e-9);
        let note = rate["note"].as_str().unwrap();
        assert!(note.contains("`spread`: std(`actual`) / std(`desired`), not a percent"), "{note}");
        assert!(note.contains("`lag_s`: the columns line up at this shift"), "{note}");
        assert!(note.contains("It is not evidence that D is high, and it is not a reason to change D.\n"), "{note}");
        assert!(note.contains("A modest `corr` beside a small `error_rms` is a hold"), "{note}");
        assert!(note.contains("not a frequency, not an overshoot, not damping, and not a gain."), "{note}");
        assert!(note.contains("`beyond` is where actual is the larger"), "{note}");
        assert!(note.contains("null on a side with no samples"), "{note}");
        assert!(note.contains("It does not say why actual varied more, and it does not name a parameter."), "{note}");
        assert!(!note.contains("percent past the command"), "{note}");
        assert!(!note.contains("varied more than the command"), "{note}");
    }

    fn push_rate(buf: &mut Vec<u8>, type_id: u8, time: u64, actual: f32, desired: f32) {
        buf.extend_from_slice(&[HEAD1, HEAD2, type_id]);
        buf.extend_from_slice(&time.to_le_bytes());
        buf.extend_from_slice(&actual.to_le_bytes());
        buf.extend_from_slice(&desired.to_le_bytes());
    }

    #[test]
    fn a_chart_draws_every_sample() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 130, "RATE", "Qff", "TimeUS,R,RDes");
        for i in 0..900u64 {
            let y = if i == 450 { 50.0 } else { 0.1 };
            push_rate(&mut buf, 130, i * 20_000, y, 0.2);
        }
        let spec = json!({
            "title": "Pitch rate",
            "slug": " pitch ",
            "axes": [
                { "label": "deg/s", "lines": [
                    { "message": "RATE", "field": "R", "name": "actual" },
                    { "message": "RATE", "field": "RDes", "name": "desired" }
                ]},
                { "label": "extra", "lines": [ { "message": "RATE", "field": "Nope" } ]}
            ]
        });
        let out = chart_bytes(&buf, &spec);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["slug"], json!("pitch"));
        assert_eq!(out["chart"]["slug"], json!("pitch"));
        assert_eq!(out["chart"]["x_label"], json!("s"));
        let actual = &out["chart"]["axes"][0]["lines"][0];
        assert_eq!(actual["name"], json!("actual"));
        let n = actual["y"].as_array().unwrap().len();
        assert_eq!(n, 900, "{n}");
        let peak = actual["y"].as_array().unwrap().iter().filter_map(|v| v.as_f64()).fold(0.0_f64, f64::max);
        assert!((peak - 50.0).abs() < 1e-6, "{peak}");
        assert_eq!(out["chart"]["axes"][0]["lines"][1]["name"], json!("desired"));
        assert!(out["note"].as_str().unwrap().contains("RATE.Nope is not in this log"));
        let missing = chart_bytes(&buf, &json!({ "axes": [] }));
        assert_eq!(missing["ok"], json!(false));
    }

    #[test]
    fn a_message_with_several_instances_is_a_line_per_instance() {
        let bytes = sitl_log("healthy");
        assert_eq!(instance_column(&bytes, "VIBE").as_deref(), Some("IMU"));
        assert_eq!(instance_column(&bytes, "RATE"), None);
        let line = |instance: Option<u64>| {
            let mut l = json!({ "message": "VIBE", "field": "VibeX" });
            if let Some(i) = instance {
                l["instance"] = json!(i);
            }
            json!({ "axes": [{ "label": "m/s/s", "lines": [l] }] })
        };
        let all = chart_bytes(&bytes, &line(None));
        let lines = all["chart"]["axes"][0]["lines"].as_array().unwrap();
        assert!(lines.len() >= 2, "{}", lines.len());
        assert_eq!(lines[0]["name"], json!("VIBE.VibeX #0"));
        assert_eq!(lines[1]["instance"], json!(1));
        for l in lines {
            let x: Vec<f64> = l["x"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
            assert!(x.windows(2).all(|w| w[1] > w[0]), "one instance's times rise: no zigzag between IMUs");
        }
        let one = chart_bytes(&bytes, &line(Some(1)));
        let lines = one["chart"]["axes"][0]["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["name"], json!("VIBE.VibeX"));
        assert_eq!(lines[0]["instance"], json!(1));
    }

    #[test]
    fn wmm_calculates_expected_earth_field() {
        // Kyiv, Ukraine: lat 50.45, lon 30.52
        let ef = expected_earth_field(50.45, 30.52).expect("expected earth field in range");
        let total_intensity = (ef[0] * ef[0] + ef[1] * ef[1] + ef[2] * ef[2]).sqrt();
        assert!(total_intensity > 450.0 && total_intensity < 550.0, "{total_intensity}");
        assert!(ef[0] > 150.0, "North component: {}", ef[0]);
        assert!(ef[2] > 400.0, "Down component: {}", ef[2]);
    }

    #[test]
    fn quaternion_rotates_vectors_and_interpolates() {
        // Test YAW_90: vector [1, 0, 0] rotated by YAW_90 becomes [0, 1, 0]
        let q_yaw90 = quaternion_from_rotation(2).unwrap();
        let rotated = quaternion_rotate(q_yaw90, [1.0, 0.0, 0.0]);
        assert!((rotated[0]).abs() < 1e-6);
        assert!((rotated[1] - 1.0).abs() < 1e-6);
        assert!((rotated[2]).abs() < 1e-6);

        // Test SLERP at t = 0.5
        let q_none = quaternion_from_rotation(0).unwrap();
        let q_half = quaternion_slerp(q_none, q_yaw90, 0.5);
        let q_yaw45 = quaternion_from_rotation(1).unwrap();
        for i in 0..4 {
            assert!((q_half[i] - q_yaw45[i]).abs() < 1e-4, "idx {i}: {} vs {}", q_half[i], q_yaw45[i]);
        }
    }

    #[test]
    fn linear_solver_and_iron_inversion_solve_accurately() {
        // 3x3 diagonal system
        let a = [
            [2.0, 0.0, 0.0],
            [0.0, 3.0, 0.0],
            [0.0, 0.0, 4.0],
        ];
        let b = [4.0, 9.0, 16.0];
        let sol = solve_linear_system(a, b).unwrap();
        assert!((sol[0] - 2.0).abs() < 1e-9);
        assert!((sol[1] - 3.0).abs() < 1e-9);
        assert!((sol[2] - 4.0).abs() < 1e-9);

        // Symmetric 3x3 inversion
        let dia = [1.0, 1.0, 1.0];
        let odi = [0.0, 0.0, 0.0];
        let inv = invert_symmetric_3x3(dia, odi).unwrap();
        assert!((inv[0][0] - 1.0).abs() < 1e-9);
        assert!((inv[1][1] - 1.0).abs() < 1e-9);
        assert!((inv[2][2] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn magfit_fits_synthetic_log_compass_parameters() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        push_fmt(&mut buf, 150, "AHR2", "Qfff", "TimeUS,Roll,Pitch,Yaw");
        push_fmt(&mut buf, 160, "MAG", "QBffffff", "TimeUS,I,MagX,MagY,MagZ,OfsX,OfsY,OfsZ");

        let push_parm = |buf: &mut Vec<u8>, name: &str, val: f32| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            let mut name_b = [0u8; 16];
            name_b[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&name_b);
            buf.extend_from_slice(&val.to_le_bytes());
        };

        push_parm(&mut buf, "AHRS_ORIGIN_LAT", 50.45);
        push_parm(&mut buf, "AHRS_ORIGIN_LON", 30.52);
        push_parm(&mut buf, "COMPASS_OFS_X", 0.0);
        push_parm(&mut buf, "COMPASS_OFS_Y", 0.0);
        push_parm(&mut buf, "COMPASS_OFS_Z", 0.0);
        push_parm(&mut buf, "COMPASS_DIA_X", 1.0);
        push_parm(&mut buf, "COMPASS_DIA_Y", 1.0);
        push_parm(&mut buf, "COMPASS_DIA_Z", 1.0);
        push_parm(&mut buf, "COMPASS_SCALE", 1.0);
        push_parm(&mut buf, "COMPASS_ORIENT", 0.0);

        let ef = expected_earth_field(50.45, 30.52).unwrap();
        let true_ofs = [45.0, -35.0, 25.0];

        for i in 0..72 {
            let t_us = (i + 1) as u64 * 100_000;
            let yaw_deg = (i as f64 * 5.0).to_radians();
            let roll_deg = ((i as f64 * 0.2).sin() * 10.0).to_radians();
            let pitch_deg = ((i as f64 * 0.3).cos() * 8.0).to_radians();

            buf.extend_from_slice(&[HEAD1, HEAD2, 150]);
            buf.extend_from_slice(&t_us.to_le_bytes());
            buf.extend_from_slice(&(roll_deg.to_degrees() as f32).to_le_bytes());
            buf.extend_from_slice(&(pitch_deg.to_degrees() as f32).to_le_bytes());
            buf.extend_from_slice(&(yaw_deg.to_degrees() as f32).to_le_bytes());

            let q = quaternion_from_euler(roll_deg, pitch_deg, yaw_deg);
            let q_inv = [q[0], -q[1], -q[2], -q[3]];
            let e_body = quaternion_rotate(q_inv, ef);

            let measured = [
                e_body[0] + true_ofs[0],
                e_body[1] + true_ofs[1],
                e_body[2] + true_ofs[2],
            ];

            buf.extend_from_slice(&[HEAD1, HEAD2, 160]);
            buf.extend_from_slice(&t_us.to_le_bytes());
            buf.push(0);
            buf.extend_from_slice(&(measured[0] as f32).to_le_bytes());
            buf.extend_from_slice(&(measured[1] as f32).to_le_bytes());
            buf.extend_from_slice(&(measured[2] as f32).to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        let out = magfit_bytes(&buf, 1, "iron", "none", true, None, None, None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["compass"], json!(1));
        assert!(out["reduction_pct"].as_f64().unwrap() > 90.0, "reduction was: {}", out["reduction_pct"]);
        assert_eq!(out["orientation"]["matches"], json!(true));
        assert_eq!(out["within_limits"], json!(true), "{}", out["outside_limits"]);

        let p = &out["params"];
        let ofs_x = p["COMPASS_OFS_X"].as_f64().unwrap();
        let ofs_y = p["COMPASS_OFS_Y"].as_f64().unwrap();
        let ofs_z = p["COMPASS_OFS_Z"].as_f64().unwrap();
        assert!((ofs_x + true_ofs[0]).abs() < 1.0, "ofs_x: {ofs_x}");
        assert!((ofs_y + true_ofs[1]).abs() < 1.0, "ofs_y: {ofs_y}");
        assert!((ofs_z + true_ofs[2]).abs() < 1.0, "ofs_z: {ofs_z}");
    }

    /// A log of a vehicle that flies with a full calibration: offsets, scale, iron matrix and, when `mot_on`,
    /// the compensation by battery current. The motors add a field that follows the current.
    fn calibrated_compass_log(mot_on: bool) -> Vec<u8> {
        const OFS: [f64; 3] = [70.0, -300.0, -120.0];
        const SCALE: f64 = 1.1;
        const DIA: [f64; 3] = [0.95, 1.04, 1.01];
        const ODI: [f64; 3] = [0.03, -0.02, 0.04];
        const MOT: [f64; 3] = [-1.0, -3.0, 12.0];
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        push_fmt(&mut buf, 150, "AHR2", "Qfff", "TimeUS,Roll,Pitch,Yaw");
        push_fmt(&mut buf, 160, "MAG", "QBfffffffff", "TimeUS,I,MagX,MagY,MagZ,OfsX,OfsY,OfsZ,MOX,MOY,MOZ");
        push_fmt(&mut buf, 170, "BAT", "QBff", "TimeUS,Inst,Volt,Curr");
        let mut parms = vec![("AHRS_ORIGIN_LAT", 50.45), ("AHRS_ORIGIN_LON", 30.52), ("COMPASS_SCALE", SCALE), ("COMPASS_ORIENT", 0.0), ("COMPASS_MOTCT", if mot_on { 2.0 } else { 0.0 })];
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            for (stem, value) in [("OFS", OFS[i]), ("DIA", DIA[i]), ("ODI", ODI[i]), ("MOT", if mot_on { MOT[i] } else { 0.0 })] {
                parms.push((Box::leak(format!("COMPASS_{stem}_{axis}").into_boxed_str()), value));
            }
        }
        for (name, value) in parms {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            let mut name_b = [0u8; 16];
            name_b[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&name_b);
            buf.extend_from_slice(&(value as f32).to_le_bytes());
        }
        let field = expected_earth_field(50.45, 30.52).unwrap();
        let floats = |buf: &mut Vec<u8>, values: &[f64]| values.iter().for_each(|v| buf.extend_from_slice(&(*v as f32).to_le_bytes()));
        for i in 0..720u64 {
            let (us, k) = ((i + 1) * 100_000, i as f64);
            let (roll, pitch, yaw) = ((k * 0.2).sin() * 25.0, (k * 0.3).cos() * 25.0, k * 5.0 % 360.0);
            let amps = 15.0 + 8.0 * (k * 0.071).sin();
            buf.extend_from_slice(&[HEAD1, HEAD2, 150]);
            buf.extend_from_slice(&us.to_le_bytes());
            floats(&mut buf, &[roll, pitch, yaw]);
            buf.extend_from_slice(&[HEAD1, HEAD2, 170]);
            buf.extend_from_slice(&us.to_le_bytes());
            buf.push(0);
            floats(&mut buf, &[24.0, amps]);
            let q = quaternion_from_euler(roll.to_radians(), pitch.to_radians(), yaw.to_radians());
            let earth = quaternion_rotate([q[0], -q[1], -q[2], -q[3]], field);
            // With the compensation the logged field is the true one. Without it the field of the motors stays in.
            let mot = if mot_on { MOT.map(|v| v * amps) } else { [0.0; 3] };
            let left = if mot_on { [0.0; 3] } else { MOT.map(|v| -v * amps) };
            buf.extend_from_slice(&[HEAD1, HEAD2, 160]);
            buf.extend_from_slice(&us.to_le_bytes());
            buf.push(0);
            floats(&mut buf, &[earth[0] + left[0], earth[1] + left[1], earth[2] + left[2], OFS[0], OFS[1], OFS[2], mot[0], mot[1], mot[2]]);
        }
        buf
    }

    #[test]
    fn a_log_the_app_has_is_found_by_its_hash() {
        let root = std::env::temp_dir().join(format!("arduloops-stored-hash-{}", std::process::id()));
        fs::create_dir_all(root.join("boot1")).unwrap();
        // The facts stand beside the vehicle folders, and are read before them.
        fs::write(root.join(".facts.json"), "{}").unwrap();
        fs::write(root.join("boot1").join("0123456789abcdef_00000045.bin"), "x").unwrap();
        let (known, unknown) = (stored_hash_under(&root, "0123456789abcdef"), stored_hash_under(&root, "fedcba9876543210"));
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(known.as_deref(), Some("boot1/0123456789abcdef_00000045.bin"));
        assert_eq!(unknown, None);
    }

    #[test]
    fn a_scan_counts_for_the_file_it_was_made_of() {
        let fact = json!({ "bytes": 10, "mtime": 5, "scan": { "version": SCAN_VERSION } });
        assert!(has_scan_of(&fact, 10, 5));
        assert!(!has_scan_of(&fact, 10, 6), "the file was written again");
        assert!(!has_scan_of(&json!({ "bytes": 10, "mtime": 5 }), 10, 5));
    }

    #[test]
    fn a_list_does_not_take_back_a_scan_stored_beside_it() {
        let map = |v: Value| v.as_object().unwrap().clone();
        let mut stored = map(json!({
            "a/same.bin": { "bytes": 10, "mtime": 5, "hash": "h", "scan": { "v": 9 } },
            "a/changed.bin": { "bytes": 10, "mtime": 5, "scan": { "v": 9 } },
        }));
        // The list began before the scans were stored, so it read all three files itself.
        add_facts(&mut stored, map(json!({
            "a/same.bin": { "bytes": 10, "mtime": 5, "board": "X" },
            "a/changed.bin": { "bytes": 12, "mtime": 6, "board": "X" },
            "a/new.bin": { "bytes": 1, "mtime": 1, "board": "X" },
        })));
        assert_eq!(stored["a/same.bin"]["scan"]["v"], json!(9));
        assert!(stored["a/changed.bin"]["scan"].is_null() && stored["a/changed.bin"]["bytes"] == json!(12));
        assert_eq!(stored["a/new.bin"]["board"], json!("X"));
    }

    /// The calibration in use is taken back in the firmware's order, so a vehicle that is calibrated well gets its own numbers.
    #[test]
    fn magfit_returns_the_calibration_a_vehicle_flies_with() {
        let near = |p: &Value, name: &str, want: f64, tol: f64| {
            let got = p[name].as_f64().unwrap_or_else(|| panic!("{name} is missing in {p}"));
            assert!((got - want).abs() < tol, "{name}: {got}, not {want}");
        };
        for mot_on in [true, false] {
            let out = magfit_bytes(&calibrated_compass_log(mot_on), 1, "iron", "current", true, None, None, None, None);
            assert_eq!(out["ok"], json!(true), "{out}");
            assert!(out["fit_error_mgauss"].as_f64().unwrap() < 1.0, "{out}");
            let (p, before) = (&out["params"], out["orig_error_mgauss"].as_f64().unwrap());
            assert!(if mot_on { before < 1.0 } else { before > 100.0 }, "{before}");
            // The mean of the diagonals goes to the scale, so only the products are fixed.
            let scale = p["COMPASS_SCALE"].as_f64().unwrap();
            for (axis, ofs, dia, mot) in [("X", 70.0, 0.95, -1.0), ("Y", -300.0, 1.04, -3.0), ("Z", -120.0, 1.01, 12.0)] {
                near(p, &format!("COMPASS_OFS_{axis}"), ofs, 1.5);
                near(p, &format!("COMPASS_MOT_{axis}"), mot, 0.05);
                assert!((p[format!("COMPASS_DIA_{axis}")].as_f64().unwrap() * scale - dia * 1.1).abs() < 0.01, "{p}");
            }
            assert_eq!(p["COMPASS_MOTCT"], json!(2));
        }
        // A fit without the compensation comes with the switch that turns the present one off.
        let out = magfit_bytes(&calibrated_compass_log(true), 1, "iron", "none", true, None, None, None, None);
        assert_eq!(out["params"]["COMPASS_MOTCT"], json!(0));
        let out = magfit_bytes(&calibrated_compass_log(false), 1, "iron", "throttle", true, None, None, None, None);
        assert_eq!(out["ok"], json!(false), "no throttle record, no throttle compensation: {out}");
        assert!(out["error"].as_str().unwrap().contains("none or current"), "{out}");
        // Offsets alone were fitted without the iron matrix and the scale in use, so they come with those at none.
        let out = magfit_bytes(&calibrated_compass_log(true), 1, "offsets", "current", true, None, None, None, None);
        assert_eq!((&out["params"]["COMPASS_DIA_X"], &out["params"]["COMPASS_ODI_X"], &out["params"]["COMPASS_SCALE"]), (&json!(1.0), &json!(0.0), &json!(1.0)), "{out}");
    }

    #[test]
    fn a_compass_field_that_follows_the_motors_is_a_finding() {
        let rows = |mot_on: bool| -> Vec<Value> {
            findings_document(&calibrated_compass_log(mot_on))["findings"].as_array().unwrap().iter().filter(|f| f["tool"] == json!("log_magfit")).cloned().collect()
        };
        let found = rows(false);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].to_string().contains("follows the motor current"), "{found:?}");
        // The vehicle compensates for it already, so nothing is left to say.
        assert!(rows(true).is_empty(), "{:?}", rows(true));
    }

    #[test]
    fn magfit_shows_every_fit_the_log_can_settle() {
        let out = magfit_bytes(&calibrated_compass_log(false), 1, "iron", "none", true, None, None, None, None);
        let fits = out["fits"].as_array().unwrap();
        let kinds: Vec<(&str, &str)> = fits.iter().map(|f| (f["fit_type"].as_str().unwrap(), f["motor_comp"].as_str().unwrap())).collect();
        // The log has a current and no throttle.
        assert_eq!(kinds, [("offsets", "none"), ("offsets", "current"), ("scale", "none"), ("scale", "current"), ("iron", "none"), ("iron", "current")]);
        assert_eq!(fits[4]["error_mgauss"], out["fit_error_mgauss"]);
        assert!(fits[4]["error_mgauss"].as_f64().unwrap() > 20.0, "the field of the motors stays in: {out}");
        assert!(fits[5]["error_mgauss"].as_f64().unwrap() < 1.0 && fits[5]["within_limits"] == json!(true), "{out}");
    }

    #[test]
    fn magfit_fails_without_coords_and_succeeds_with_override() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        push_fmt(&mut buf, 150, "AHR2", "Qfff", "TimeUS,Roll,Pitch,Yaw");
        push_fmt(&mut buf, 160, "MAG", "QBffffff", "TimeUS,I,MagX,MagY,MagZ,OfsX,OfsY,OfsZ");

        // Notice: NO AHRS_ORIGIN_LAT / LON, and NO ORGN / GPS messages in buf.
        let earth = expected_earth_field(50.45, 30.52).unwrap();
        for i in 0..100 {
            let roll = (i as f64 * 3.6).to_radians();
            let pitch = ((i as f64 * 2.5).sin() * 45.0).to_radians();
            let yaw = (i as f64 * 7.2).to_radians();
            let q = quaternion_from_euler(roll, pitch, yaw);
            let q_inv = [q[0], -q[1], -q[2], -q[3]];
            let expected_body = quaternion_rotate(q_inv, earth);

            // AHR2
            buf.extend_from_slice(&[HEAD1, HEAD2, 150]);
            buf.extend_from_slice(&(i as u64 * 20_000).to_le_bytes());
            buf.extend_from_slice(&(roll.to_degrees() as f32).to_le_bytes());
            buf.extend_from_slice(&(pitch.to_degrees() as f32).to_le_bytes());
            buf.extend_from_slice(&(yaw.to_degrees() as f32).to_le_bytes());

            // MAG
            buf.extend_from_slice(&[HEAD1, HEAD2, 160]);
            buf.extend_from_slice(&(i as u64 * 20_000).to_le_bytes());
            buf.push(0); // compass 1
            buf.extend_from_slice(&(expected_body[0] as f32).to_le_bytes());
            buf.extend_from_slice(&(expected_body[1] as f32).to_le_bytes());
            buf.extend_from_slice(&(expected_body[2] as f32).to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        // Without coords: must fail with informative error
        let fail_res = magfit_bytes(&buf, 1, "iron", "none", true, None, None, None, None);
        assert_eq!(fail_res["ok"], json!(false));
        assert!(fail_res["error"].as_str().unwrap().contains("No GPS or origin coordinates found"));

        // With manual lat and lon: succeeds
        let ok_res = magfit_bytes(&buf, 1, "iron", "none", true, None, None, Some(50.45), Some(30.52));
        assert_eq!(ok_res["ok"], json!(true), "{ok_res}");
        assert_eq!(ok_res["coordinates"]["source"], json!("manual"));
        assert_eq!(ok_res["coordinates"]["lat"], json!(50.45));
        assert_eq!(ok_res["coordinates"]["lon"], json!(30.52));
    }

    /// A log recorded by scripts/sitl-test-logs.py: ArduCopter SITL flying with one known fault.
    fn sitl_log(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dflog/testdata/sitl").join(format!("{name}.bin"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}. Record it with scripts/sitl-test-logs.py", path.display()))
    }

    #[test]
    #[ignore]
    fn sitl_dump() {
        let which = std::env::var("SITL_DUMP").unwrap_or_default();
        let bytes = sitl_log(&which);
        let res = match which.as_str() {
            "motors" => motor_balance_bytes(&bytes, None, None),
            "notch" | "notch_off" => filter_review_bytes(&bytes, None, None),
            "magfit" => magfit_bytes(&bytes, 1, "iron", "none", true, None, None, None, None),
            "pid" | "plane_pid" | "sysid" => json!(["roll", "pitch", "yaw"].map(|a| pid_review_bytes(&bytes, Some(a), None, None))),
            "rover" => json!({
                "audit": audit_bytes(&bytes),
                "pid": (["steering", "speed"].map(|a| pid_review_bytes(&bytes, Some(a), None, None))),
                "filter": filter_review_bytes(&bytes, None, None),
                "motors": motor_balance_bytes(&bytes, None, None),
            }),
            "healthy" => json!({
                "audit": audit_bytes(&bytes),
                "filter": filter_review_bytes(&bytes, None, None),
                "motors": motor_balance_bytes(&bytes, None, None),
            }),
            _ => audit_bytes(&bytes),
        };
        println!("DUMP {}", serde_json::to_string_pretty(&res).unwrap());
    }

    #[test]
    fn a_log_is_known_by_its_head_whatever_its_length() {
        let log = sitl_log("ekf_lane");
        // The board's file may end earlier or later than its listed size: the head stays the same.
        assert_eq!(head_hash(&log), head_hash(&log[..HEAD_HASH_BYTES]));
        assert_eq!(head_hash(&log), head_hash(&log[..log.len() - 1000]));
        assert_ne!(head_hash(&log), head_hash(&sitl_log("gps_loss")));
        assert_eq!(head_hash(&log).len(), 16);
    }

    #[test]
    fn a_boot_line_names_the_board_and_its_hardware_id() {
        assert_eq!(
            boot_board_line("MatekH743-bdshot 00310049 32335117 37353639"),
            Some(("MatekH743-bdshot".to_string(), "003100493233511737353639".to_string()))
        );
        assert_eq!(boot_board_line("CubeOrange 003A0028 3131510E 37363531").map(|b| b.1), Some("003A00283131510E37363531".to_string()));
        assert_eq!(boot_board_line("Frame: QUAD/X"), None);
        assert_eq!(boot_board_line("ArduCopter V4.7.2 (fb773567)"), None);
        assert_eq!(boot_board_line("RCOut: DS600:1-4 PWM:5-12"), None);
    }

    #[test]
    fn sitl_log_identity_reads_vehicle_and_parameters() {
        // A SITL log has no boot line with a hardware id: the key comes from the folder it is stored in.
        let id = log_identity_bytes(&sitl_log("healthy")).unwrap();
        assert_eq!(id.key, "");
        assert_eq!(id.vehicle, "copter");
        assert!(id.params.len() > 500, "{}", id.params.len());
        assert_eq!(id.params.get("FRAME_CLASS"), Some(&1.0));
    }

    #[test]
    fn sitl_motor_balance_finds_the_weak_motor() {
        // Motor 1 gives 8% less thrust (SIM_ENGINE_MUL 0.92 on motor 1): it runs harder than the rest.
        let res = motor_balance_bytes(&sitl_log("motors"), None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let motors = res["motors"].as_array().unwrap();
        assert_eq!(motors.len(), 4, "{res}");
        let diff = |i: usize| motors[i]["diff_pct"].as_f64().unwrap();
        assert!(diff(0) > 1.5, "{res}");
        assert!((1..4).all(|i| diff(i) < 0.0), "{res}");
        // Motor 1 of a Quad X is front right and spins counter-clockwise: the groups follow the frame's matrix.
        assert_eq!(res["frame"]["name"], json!("QUAD X"), "{res}");
        let b = &res["balance"];
        assert!(b["cg_pitch_bias_pct"].as_f64().unwrap() > 0.0, "{b}");
        assert!(b["cg_roll_bias_pct"].as_f64().unwrap() < 0.0, "{b}");
        assert!(b["yaw_twist_pct"].as_f64().unwrap() < 0.0, "{b}");
    }

    #[test]
    fn the_throttle_of_a_plane_is_in_percent() {
        let read = |labels: &str, value: f64| {
            let mut log = Vec::new();
            push_fmt(&mut log, 12, "CTUN", "Qff", labels);
            push_row(&mut log, 12, "Qff", &[1.0, 0.0, value]);
            let mut out = None;
            walk_only(&log, &parse_formats(&log), &["CTUN"], |fmt, _, values| out = throttle_out(fmt, values), &mut false);
            out.unwrap()
        };
        assert_eq!(read("TimeUS,NavRoll,ThO", 75.0), 0.75);
        assert_eq!(read("TimeUS,ThI,ThO", 0.5), 0.5);
    }

    #[test]
    fn motor_balance_takes_motors_9_to_12_by_their_own_functions() {
        // A 12-motor frame as ArduPilot numbers it: 33..40 for motors 1..8 and 82..85 for 9..12. Output 13 is a tilt
        // servo (41), which is not a motor. Motor 12, on output 12, works harder.
        let mut log = Vec::new();
        push_fmt(&mut log, 11, "PARM", "QNf", "TimeUS,Name,Value");
        let columns: Vec<String> = (1..=14).map(|i| format!("C{i}")).collect();
        push_fmt(&mut log, 12, "RCOU", "QHHHHHHHHHHHHHH", &format!("TimeUS,{}", columns.join(",")));
        for (output, function) in (1..=8).zip(33..).chain((9..=12).zip(82..)).chain([(13, 41)]) {
            log.extend_from_slice(&[HEAD1, HEAD2, 11]);
            log.extend_from_slice(&0u64.to_le_bytes());
            let mut name = [0u8; 16];
            let text = format!("SERVO{output}_FUNCTION");
            name[..text.len()].copy_from_slice(text.as_bytes());
            log.extend_from_slice(&name);
            log.extend_from_slice(&(function as f32).to_le_bytes());
        }
        for i in 0..100u64 {
            let mut row = vec![(i * 100_000) as f64];
            row.extend([1500.0; 11]);
            row.extend([1700.0, 1100.0, 0.0]);
            push_row(&mut log, 12, "QHHHHHHHHHHHHHH", &row);
        }
        let res = motor_balance_bytes(&log, None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let motors: Vec<(u64, u64)> = res["motors"].as_array().unwrap().iter().map(|m| (m["motor"].as_u64().unwrap(), m["channel"].as_u64().unwrap())).collect();
        assert_eq!(motors, (1..=12).map(|i| (i, i)).collect::<Vec<_>>(), "{res}");
        assert_eq!(res["motors"][11]["avg_pwm"], json!(1700.0), "{res}");
    }

    #[test]
    fn sitl_filter_review_proposes_a_notch_that_takes_delay_off() {
        // Motor noise near 85 Hz and its second harmonic, the notch off, the gyro low-pass at 20 Hz.
        // The ESC notch follows the motors' average in each batch: with all motors alike it needs no
        // Multi-Source, and the proposal leaves no more noise with less delay than the low-pass alone.
        // It also sets REF, or the notch would not follow the motors at all.
        let res = filter_review_bytes(&sitl_log("notch_off"), None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let proposed = &res["proposed_params"];
        assert_eq!(proposed["INS_HNTCH_ENABLE"], json!(1.0), "{proposed}");
        assert_eq!(proposed["INS_HNTCH_HMNCS"], json!(3.0), "{proposed}");
        // Turning the notch on writes every value; Multi-Source (OPTS bit 1) stays off.
        assert_eq!(proposed["INS_HNTCH_OPTS"].as_f64().map(|v| v as u32 & 2), Some(0), "{proposed}");
        // An ESC notch tracks only with REF 1; REF 0 (the default) leaves it at FREQ.
        assert_eq!(proposed["INS_HNTCH_MODE"], json!(3.0), "{proposed}");
        assert_eq!(proposed["INS_HNTCH_REF"], json!(1.0), "{proposed}");
        // FREQ is the lowest frequency of a tracking notch: well under the line, which dips with the throttle.
        assert!((38.0..=46.0).contains(&proposed["INS_HNTCH_FREQ"].as_f64().unwrap()), "{proposed}");
        assert!(proposed["INS_GYRO_FILTER"].as_f64().unwrap() > 20.0, "{proposed}");
        let sim = &res["simulation"];
        assert!(sim["proposed_phase_delay_ms"].as_f64().unwrap() < sim["current_phase_delay_ms"].as_f64().unwrap(), "{sim}");
        assert!(sim["proposed_attenuation_db"].as_f64().unwrap() >= sim["current_attenuation_db"].as_f64().unwrap() - 0.1, "{sim}");
    }

    #[test]
    fn sitl_filter_review_moves_a_misplaced_throttle_notch() {
        // Motor noise near 155 Hz at hover; the throttle notch is set at 60 Hz with REF 0.3.
        let res = filter_review_bytes(&sitl_log("notch"), None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let peak = res["primary_peak_hz"].as_f64().unwrap();
        assert!((130.0..=185.0).contains(&peak), "{peak}");
        assert!(res["tracked_notch_hz"].as_f64().unwrap() < 90.0, "{res}");
        assert_eq!(res["harmonics"][0]["notched"], json!(false), "{}", res["harmonics"]);
        let proposed = &res["proposed_params"];
        assert!((proposed["INS_HNTCH_FREQ"].as_f64().unwrap() - peak).abs() <= 5.0, "{proposed}");
        assert!((0.25..=0.5).contains(&proposed["INS_HNTCH_REF"].as_f64().unwrap()), "{proposed}");
        // The whole recommended setting, the values it keeps too.
        assert_eq!(proposed["INS_HNTCH_ENABLE"], json!(1.0), "{proposed}");
        assert!(proposed["INS_GYRO_FILTER"].is_number() && proposed["INS_HNTCH_BW"].is_number(), "{proposed}");
        assert_eq!(res["needs_update"], json!(true), "{res}");
        // The post-filter batch (INS_LOG_BAT_OPT 4) is read as such, not guessed from its level.
        assert!(res["measured_post_filter"]["attenuation_db"].as_f64().unwrap() > 0.0, "{res}");
    }

    #[test]
    fn sitl_filter_review_reads_raw_imu_like_webtools() {
        // The notch flight with GYR instead of the gyro batch: primary gyro before and after the filters.
        let res = filter_review_bytes(&sitl_log("notch_raw"), None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let source = res["source"].as_str().unwrap();
        assert!(source.starts_with("raw IMU GYR (INS_RAW_LOG_OPT 9), the gyro before and after the filters"), "{source}");
        assert!(source.contains("1024-sample Hann windows with 50% overlap"), "{source}");
        let peak = res["primary_peak_hz"].as_f64().unwrap();
        assert!((130.0..=185.0).contains(&peak), "{peak}");
        assert!((proposed_freq(&res) - peak).abs() <= 5.0, "{res}");
        // Instance 1 is the post-filter copy of gyro 0 (instance + gyro count), measured not simulated.
        assert!(res["measured_post_filter"]["attenuation_db"].as_f64().unwrap() > 0.0, "{res}");
    }

    fn proposed_freq(res: &Value) -> f64 {
        res["proposed_params"]["INS_HNTCH_FREQ"].as_f64().unwrap()
    }

    #[test]
    fn sitl_audit_reads_an_ekf_lane_switch() {
        // An accelerometer bias on IMU 1 in flight moves EKF3 to the second lane.
        let res = audit_bytes(&sitl_log("ekf_lane"));
        assert_eq!(res["ok"], json!(true), "{res}");
        let nav = &res["navigation"];
        assert!(nav["ekf_lane_switches"].as_array().unwrap().iter().any(|row| row["new_core"] == json!(1)), "{nav}");
        assert_eq!(nav["armed_min_fix_type"], json!(6), "{nav}");
        assert_eq!(res["health"]["categories"]["ekf"]["status"], json!("WARN"), "{res}");
        let modes: Vec<&str> = res["modes"].as_array().unwrap().iter().filter_map(|row| row["mode"].as_str()).collect();
        assert_eq!(modes, ["GUIDED", "LOITER", "LAND"], "{res}");
    }

    #[test]
    fn sitl_audit_reads_gps_loss_and_the_ekf_failsafe() {
        // GPS switched off in Loiter: EKF failsafe, then Land without position.
        let res = audit_bytes(&sitl_log("gps_loss"));
        assert_eq!(res["ok"], json!(true), "{res}");
        let nav = &res["navigation"];
        assert!(nav["armed_min_fix_type"].as_u64().unwrap() < 3, "{nav}");
        assert_eq!(nav["ekf_failsafes"], json!(1), "{nav}");
        assert_eq!(res["health"]["categories"]["ekf"]["status"], json!("FAIL"), "{res}");
        assert_ne!(res["health"]["categories"]["gps"]["status"], json!("PASS"), "{res}");
        assert!(res["flight"]["last_disarmed_us"].as_u64().unwrap() > 0, "{res}");
        assert_eq!(res["modes"].as_array().unwrap().last().unwrap()["mode"], json!("LAND"), "{res}");
    }

    #[test]
    fn sitl_magfit_finds_the_compass_offsets() {
        // SIM_MAG1_OFS 120, -80, 60 with COMPASS_OFS at 0. Z is the least covered axis in this flight.
        let res = magfit_bytes(&sitl_log("magfit"), 1, "iron", "none", true, None, None, None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        let p = &res["params"];
        let ofs = |axis: &str| p[format!("COMPASS_OFS_{axis}")].as_f64().unwrap();
        assert!((ofs("X") - 120.0).abs() < 15.0, "{p}");
        assert!((ofs("Y") + 80.0).abs() < 15.0, "{p}");
        assert!((ofs("Z") - 60.0).abs() < 40.0, "{p}");
        assert!(res["fit_error_mgauss"].as_f64().unwrap() < res["orig_error_mgauss"].as_f64().unwrap(), "{res}");
        assert_eq!(res["orientation"]["matches"], json!(true), "{res}");
    }

    #[test]
    fn sitl_pid_review_measures_roll_and_pitch_from_stick_doublets() {
        let bytes = sitl_log("pid");
        for axis in ["roll", "pitch"] {
            let res = pid_review_bytes(&bytes, Some(axis), None, None);
            assert_eq!(res["ok"], json!(true), "{res}");
            assert_eq!(res["controller"], json!("copter"), "{res}");
            let m = &res["metrics"];
            assert!(res.get("step_response_unavailable").map_or(true, Value::is_null), "{axis}: {res}");
            assert!((5.0..=200.0).contains(&m["rise_time_ms"].as_f64().unwrap()), "{axis}: {m}");
            assert!(m["overshoot_pct"].is_number(), "{axis}: {m}");
            assert!((0.0..=90.0).contains(&m["phase_margin_deg"].as_f64().unwrap()), "{axis}: {m}");
            // A 100 Hz log measures up to 50 Hz; the phase may not cross -180° below that, and then
            // there is no gain margin to report.
            assert!(m["gain_margin_db"].as_f64().map_or(true, |gm| gm > 0.0), "{axis}: {m}");
            // An established response proposes: changed gains, or the logged ones it supports. An empty proposal says why.
            let proposed = res["proposed_params"].as_object().unwrap();
            let diagnosis = res["diagnosis"].to_string();
            assert_eq!(proposed.is_empty(), res["pace"].is_null() || res["no_proposal"].is_string(), "{axis}: {res}");
            assert_eq!(res["pace"].is_null(), diagnosis.contains("not established"), "{axis}: {res}");
            if diagnosis.contains("No measured number supports") {
                for (name, value) in proposed {
                    assert_eq!(Some(value), res["current_params"].get(name), "{axis}: {name}");
                }
            }
        }
        // Yaw follows its target slowly in these doublets: the result says so instead of a number.
        let yaw = pid_review_bytes(&bytes, Some("yaw"), None, None);
        assert!(yaw["metrics"]["rise_time_ms"].is_null() == yaw["step_response_unavailable"].is_string(), "{yaw}");
    }

    #[test]
    fn sitl_healthy_flight_fires_no_rule() {
        // The control case: a throttle notch on the motor line, failsafes set, nothing wrong.
        let bytes = sitl_log("healthy");
        let audit = audit_bytes(&bytes);
        assert_eq!(audit["health"]["status"], json!("PASS"), "{audit}");
        assert_eq!(audit["verdict"]["issues"], json!([]), "{audit}");
        // The rules read the time between ArduCopter's NotLanded and LandComplete events.
        assert_eq!(audit["flight"]["phases"], json!("armed_and_land_detector"), "{}", audit["flight"]);
        assert!(audit["flight"]["in_air_s"].as_f64().unwrap() > 30.0, "{}", audit["flight"]);
        assert_eq!(audit["navigation"]["ekf_source"], json!("XKF4"), "{}", audit["navigation"]);
        // EKF3's one in-flight yaw alignment after takeoff is not a reset.
        assert!(audit["navigation"]["ekf_yaw_resets"].as_u64().unwrap() >= 1, "{}", audit["navigation"]);
        assert!(audit["navigation"]["ekf_yaw_alignments"].as_u64().unwrap() >= 1, "{}", audit["navigation"]);
        let filter = filter_review_bytes(&bytes, None, None);
        assert_eq!(filter["needs_update"], json!(false), "{filter}");
        assert!(filter["harmonics"].as_array().unwrap().iter().all(|row| row["notched"] == json!(true)), "{}", filter["harmonics"]);
        let motors = motor_balance_bytes(&bytes, None, None);
        assert_eq!(motors["issues"], json!([]), "{motors}");
        assert_eq!(motors["balance"]["status"], json!("balanced"), "{motors}");
    }

    #[test]
    fn sitl_audit_reads_heavy_vibration() {
        // SIM_VIB_FREQ near 95 Hz with a 50 m/s/s amplitude on both IMUs.
        let res = audit_bytes(&sitl_log("vibration"));
        assert_ne!(res["health"]["categories"]["vibrations"]["status"], json!("PASS"), "{res}");
        let peak = ["vibe_x_max", "vibe_y_max", "vibe_z_max"].iter().map(|k| res["vibrations"][*k].as_f64().unwrap()).fold(0.0, f64::max);
        assert!(peak > 30.0, "{}", res["vibrations"]);
        // The level held through the flight on each IMU, not one sample, is over ArduPilot's 30 m/s².
        let p95 = res["vibrations"]["p95_per_imu"].as_array().unwrap();
        assert_eq!(p95.len(), 2, "{}", res["vibrations"]);
        assert!(p95.iter().all(|row| (30.0..60.0).contains(&row["p95_ms2"].as_f64().unwrap())), "{}", res["vibrations"]);
        let messages = issue_messages(&res);
        assert_eq!(messages.iter().filter(|m| m.contains("vibration") && m.contains("in flight (95th percentile")).count(), 2, "{messages:?}");
    }

    #[test]
    fn sitl_audit_reads_a_motor_loss_as_lost_control() {
        // Motor 1 stops in a hover. SITL levels the vehicle on the ground, so no crash check fires:
        // the fall itself is ATT far from its desired attitude, and the motors at full output.
        let res = audit_bytes(&sitl_log("crash"));
        assert_eq!(res["health"]["categories"]["crash"]["status"], json!("FAIL"), "{res}");
        assert_eq!(res["health"]["status"], json!("FAIL"), "{res}");
        assert!(res["verdict"]["issues"].as_array().unwrap().iter().any(|i| i["message"].as_str().unwrap().starts_with("Attitude control lost")), "{res}");
        assert!(res["motors"]["saturation_count"].as_u64().unwrap() > 0, "{res}");
    }

    /// PARM rows, ARM rows and IMU rows with ArduPilot's IMU format, for the IMU calibration rules of the audit.
    fn imu_cal_log(params: &[(&str, f32)], imu_rows: &[(u64, u8, f32, u8, u8)], armed_from_us: u64) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        push_fmt(&mut buf, 141, "ARM", "QB", "TimeUS,ArmState");
        push_fmt(&mut buf, 142, "IMU", "QBffffffIIfBBHH", "TimeUS,I,GyrX,GyrY,GyrZ,AccX,AccY,AccZ,EG,EA,T,GH,AH,GHz,AHz");
        for (name, value) in params {
            buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            let mut bytes = [0u8; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&bytes);
            buf.extend_from_slice(&value.to_le_bytes());
        }
        let mut armed = false;
        for &(us, inst, temp, gh, ah) in imu_rows {
            if !armed && us >= armed_from_us {
                armed = true;
                buf.extend_from_slice(&[HEAD1, HEAD2, 141]);
                buf.extend_from_slice(&us.to_le_bytes());
                buf.push(1);
            }
            buf.extend_from_slice(&[HEAD1, HEAD2, 142]);
            buf.extend_from_slice(&us.to_le_bytes());
            buf.push(inst);
            for v in [0.0f32, 0.0, 0.0, 0.0, 0.0, -9.8] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&temp.to_le_bytes());
            buf.extend_from_slice(&[gh, ah]);
            buf.extend_from_slice(&1000u16.to_le_bytes());
            buf.extend_from_slice(&1000u16.to_le_bytes());
        }
        buf
    }

    fn issue_messages(res: &Value) -> Vec<String> {
        res["verdict"]["issues"].as_array().unwrap().iter().map(|i| i["message"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn audit_reads_imu_calibration_temperature_range_and_health() {
        let params = [
            // IMU 1: no accelerometer calibration; a gyro temperature calibration for 10..40 °C.
            ("INS_ACC_ID", 1.0), ("INS_ACCOFFS_X", 0.0), ("INS_ACCOFFS_Y", 0.0), ("INS_ACCOFFS_Z", 0.0),
            ("INS_ACCSCAL_X", 1.0), ("INS_ACCSCAL_Y", 1.0), ("INS_ACCSCAL_Z", 1.0),
            ("INS_TCAL1_ENABLE", 1.0), ("INS_TCAL1_TMIN", 10.0), ("INS_TCAL1_TMAX", 40.0), ("INS_TCAL1_GYR1_X", 5.0),
            // IMU 2: a scale past what AccelCalibrator accepts; a temperature calibration still learning.
            ("INS_ACC2_ID", 2.0), ("INS_ACC2OFFS_X", 0.1), ("INS_ACC2OFFS_Y", -0.2), ("INS_ACC2OFFS_Z", 0.3),
            ("INS_ACC2SCAL_X", 1.3), ("INS_ACC2SCAL_Y", 1.0), ("INS_ACC2SCAL_Z", 1.0),
            ("INS_TCAL2_ENABLE", 2.0), ("INS_TCAL2_TMIN", 10.0), ("INS_TCAL2_TMAX", 40.0), ("INS_TCAL2_ACC1_X", 5.0),
        ];
        let rows = [
            // Before arming: IMU 1 below its range does not count.
            (1_000_000, 0, 5.0, 1, 1), (1_000_000, 1, 45.0, 1, 1),
            (3_000_000, 0, 30.0, 1, 1), (3_000_000, 1, 45.0, 1, 1),
            (4_000_000, 0, 45.5, 1, 1), (4_000_000, 1, 46.0, 1, 0),
            (5_000_000, 0, 44.0, 1, 1), (5_000_000, 1, 46.0, 1, 1),
        ];
        let res = audit_bytes(&imu_cal_log(&params, &rows, 2_000_000));
        let messages = issue_messages(&res);
        let fired = |part: &str| messages.iter().filter(|m| m.contains(part)).count();
        assert_eq!(fired("IMU 1 accelerometer is not calibrated: INS_ACCOFFS_X/Y/Z are all 0"), 1, "{messages:?}");
        assert_eq!(fired("IMU 2 accelerometer calibration is outside"), 1, "{messages:?}");
        assert_eq!(fired("scale 1.300, 1.000, 1.000"), 1, "{messages:?}");
        assert_eq!(fired("IMU 1 temperature was 45.5 °C at TimeUS 4000000, outside its temperature calibration range 10.0..40.0 °C (INS_TCAL1_TMIN/TMAX)"), 1, "{messages:?}");
        assert_eq!(fired("holds the gyro correction"), 1, "{messages:?}");
        // ENABLE 2 learns a calibration and applies none, so its range is not a finding.
        assert_eq!(fired("IMU 2 temperature"), 0, "{messages:?}");
        assert_eq!(fired("IMU 2 accelerometer reported unhealthy in 1 of 3 IMU records while armed, first at TimeUS 4000000"), 1, "{messages:?}");
        assert_eq!(fired("gyro reported unhealthy"), 0, "{messages:?}");
        assert!(res["verdict"]["issues"].as_array().unwrap().iter().filter(|i| i["message"].as_str().unwrap().starts_with("IMU")).all(|i| i["category"] == json!("hardware")), "{res}");

        let imu = &res["hardware"]["imu"];
        assert_eq!(imu[0]["accel_calibration"], json!("none"), "{imu}");
        assert_eq!(imu[0]["temp_cal"], json!(["gyro"]), "{imu}");
        assert_eq!(imu[0]["temp_min_c"], json!(30.0), "{imu}");
        assert_eq!(imu[1]["accel_calibration"], json!("out_of_range"), "{imu}");
        assert_eq!(imu[1]["temp_cal"], json!([]), "{imu}");
        assert_eq!(imu[1]["accel_unhealthy_records"], json!(1), "{imu}");
    }

    #[test]
    fn a_calibrated_healthy_imu_in_its_temperature_range_fires_no_imu_rule() {
        let params = [
            ("INS_ACC_ID", 1.0), ("INS_ACCOFFS_X", 0.12), ("INS_ACCOFFS_Y", -0.05), ("INS_ACCOFFS_Z", 0.4),
            ("INS_ACCSCAL_X", 1.01), ("INS_ACCSCAL_Y", 0.99), ("INS_ACCSCAL_Z", 1.0),
            ("INS_TCAL1_ENABLE", 1.0), ("INS_TCAL1_TMIN", 10.0), ("INS_TCAL1_TMAX", 50.0), ("INS_TCAL1_ACC1_X", 5.0),
            // The fourth IMU is named INS4_..., with no number in its TCAL prefix.
            ("INS4_ACC_ID", 4.0), ("INS4_ACCOFFS_X", 0.0), ("INS4_ACCOFFS_Y", 0.0), ("INS4_ACCOFFS_Z", 0.0),
            ("INS4_ACCSCAL_X", 1.0), ("INS4_ACCSCAL_Y", 1.0), ("INS4_ACCSCAL_Z", 1.0),
        ];
        let rows = [(1_000_000, 0, 20.0, 1, 1), (2_000_000, 0, 48.0, 1, 1)];
        let res = audit_bytes(&imu_cal_log(&params, &rows, 0));
        assert_eq!(issue_messages(&res), vec!["IMU 4 accelerometer is not calibrated: INS4_ACCOFFS_X/Y/Z are all 0.".to_string()], "{res}");
        assert_eq!(res["hardware"]["imu"][0]["accel_calibration"], json!("ok"), "{res}");
        assert_eq!(res["hardware"]["imu"][0]["temp_cal"], json!(["accelerometer"]), "{res}");
    }

    #[test]
    fn sitl_pid_review_reads_system_id_chirps() {
        // ArduCopter's System ID mode on the roll, then the pitch angle input, from Stabilize: the
        // indoor test. It gives what the stick doublets give.
        let chirp = sitl_log("sysid");
        let doublets = sitl_log("pid");
        for axis in ["roll", "pitch"] {
            let a = pid_review_bytes(&chirp, Some(axis), None, None);
            let b = pid_review_bytes(&doublets, Some(axis), None, None);
            let rise = |r: &Value| r["metrics"]["rise_time_ms"].as_f64().unwrap();
            let pm = |r: &Value| r["metrics"]["phase_margin_deg"].as_f64().unwrap();
            assert!((rise(&a) - rise(&b)).abs() < 5.0, "{axis}: {} vs {}", a["metrics"], b["metrics"]);
            assert!((pm(&a) - pm(&b)).abs() < 8.0, "{axis}: {} vs {}", a["metrics"], b["metrics"]);
            assert_eq!(a["logging"]["attitude_fast"], json!(true), "{}", a["logging"]);
            assert_eq!(a["logging"]["pid"], json!(true), "{}", a["logging"]);
            assert!(a["logging"]["firmware"].as_str().unwrap().starts_with("ArduCopter"), "{}", a["logging"]);
            assert_eq!(a["logging"]["bits_set"], json!([0, 1, 2, 12]), "{}", a["logging"]);
            assert_eq!(a["logging"]["gaps"], json!(0), "{}", a["logging"]);
            // The two chirps: roll (SID_AXIS 1), then pitch (SID_AXIS 2), each with its bounds.
            let runs = a["system_id_runs"].as_array().unwrap();
            assert_eq!(runs.iter().map(|r| r["axis"].as_str().unwrap()).collect::<Vec<_>>(), ["roll", "pitch"], "{runs:?}");
            assert!(runs.iter().all(|r| r["end_us"].as_u64().unwrap() > r["start_us"].as_u64().unwrap()), "{runs:?}");
            // SITL's rate loops track cleanly: nothing holds as an oscillation.
            assert!(a["diagnosis"].as_array().unwrap().iter().all(|d| !d.as_str().unwrap().contains("oscillation")), "{}", a["diagnosis"]);
            assert!(a["logging"]["docs"]["LOG_BITMASK"].as_str().unwrap().contains("/copter/docs/parameters.html#log-bitmask"), "{}", a["logging"]);
        }
    }

    #[test]
    fn sitl_pid_review_reads_the_fixed_wing_loops() {
        // ArduPlane in FBWA with aileron doublets; LOG_BITMASK bit 20 writes the loops at full rate.
        let res = pid_review_bytes(&sitl_log("plane_pid"), Some("roll"), None, None);
        assert_eq!(res["ok"], json!(true), "{res}");
        assert_eq!(res["controller"], json!("fixed wing"), "{res}");
        assert!((100.0..=600.0).contains(&res["metrics"]["rise_time_ms"].as_f64().unwrap()), "{}", res["metrics"]);
        assert_eq!(res["logging"]["attitude_fullrate"], json!(true), "{}", res["logging"]);
        assert!(res["logging"].get("pid").is_none(), "{}", res["logging"]);
        assert!(res["logging"]["firmware"].as_str().unwrap().starts_with("ArduPlane"), "{}", res["logging"]);
        assert!(res["logging"]["docs"]["LOG_BITMASK"].as_str().unwrap().contains("/plane/docs/"), "{}", res["logging"]);
    }

    #[test]
    fn sitl_a_rovers_log_is_read_as_a_rovers() {
        // A drive in MANUAL, ACRO, RTL and HOLD, armed before the EKF had a position.
        let bytes = sitl_log("rover");
        assert_eq!(log_identity_bytes(&bytes).unwrap().vehicle, "rover");
        let audit = audit_bytes(&bytes);
        assert_eq!(audit["health"]["status"], json!("PASS"), "{audit}");
        assert_eq!(issue_ids(&audit), ids(&[("info", "audit.ekf_unneeded"), ("warning", "audit.battery_fs_off")]));
        let modes: Vec<&str> = audit["modes"].as_array().unwrap().iter().map(|m| m["mode"].as_str().unwrap()).collect();
        assert_eq!(modes, ["MANUAL", "ACRO", "RTL", "HOLD"]);
        assert_eq!(audit["hardware"]["servo_motors"], json!([]), "{}", audit["hardware"]);
        assert_eq!(scan_bytes(&bytes).0["flags"], json!([]));

        // PIDS and PIDA go on in MANUAL and HOLD with their last values: that time is not the loop's.
        let steering = pid_review_bytes(&bytes, Some("steering"), None, None);
        assert_eq!((&steering["ok"], &steering["controller"], &steering["unit"]), (&json!(true), &json!("rover"), &json!("deg/s")), "{steering}");
        assert!(steering["idle_s"].as_f64().unwrap() > 15.0, "{steering}");
        assert!(steering["not_measured"].is_null(), "{steering}");
        assert!((1.0..15.0).contains(&steering["metrics"]["bandwidth_hz"].as_f64().unwrap()), "{}", steering["metrics"]);
        assert!(steering["current_params"]["ATC_STR_RAT_FF"].is_number(), "{steering}");
        // The stand's feed-forward is the simulator's: near what the turns measure, so nothing is proposed.
        assert_eq!(steering["feed_forward"]["far"], json!(false), "{}", steering["feed_forward"]);
        assert_eq!(steering["proposed_params"], json!({}), "{steering}");
        // One speed was held almost to the end: there is no commanded motion to measure the loop by.
        let speed = pid_review_bytes(&bytes, Some("speed"), None, None);
        assert_eq!((&speed["ok"], &speed["unit"], &speed["unmeasured"]), (&json!(true), &json!("m/s"), &json!("moves")), "{speed}");
        // CRUISE_THROTTLE 60 at CRUISE_SPEED 5 asks for more throttle than the drive took. The I term held the speed.
        assert!(speed["feed_forward"]["far"] == json!(true) && speed["diagnosis"].to_string().contains("It took 25% of throttle to hold 3.6 m/s"), "{speed}");
        let found = findings_document(&bytes);
        let found = found["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "pid_feed_forward").expect("the speed's feed-forward");
        assert_eq!((&found["severity"], &found["values"]["axis"]), (&json!("info"), &json!("speed")), "{found}");
        assert!(pid_review_bytes(&bytes, Some("roll"), None, None)["error"].is_string());

        assert!(motor_balance_bytes(&bytes, None, None)["error"].as_str().unwrap().contains("rover"));
        assert!(filter_review_bytes(&bytes, None, None)["error"].as_str().unwrap().contains("No gyro vibration data"));
    }

    #[test]
    fn filter_review_simulates_notch_attenuation_and_phase_delay() {
        let (gain_center, _) = notch_response(150.0, 50.0, 1000.0, 150.0);
        assert!(gain_center < 0.05, "Notch center gain should be deep null, was {gain_center}");

        let (gain_far, _) = notch_response(150.0, 50.0, 1000.0, 30.0);
        assert!((gain_far - 1.0).abs() < 0.25, "Passband gain should be near 1.0, was {gain_far}");

        // A motor line at 100 Hz with loud 2nd and 3rd harmonics on a quiet floor.
        let spectrum: Vec<(f64, f64)> = (20..1000).map(|f| {
            let f = f as f64;
            let amp = if [100.0, 200.0, 300.0].iter().any(|h| (f - h).abs() < 4.0) { 10.0 } else { 0.01 };
            (f, amp)
        }).collect();
        let plan = |hmncs: u32, lpf: f64| NotchPlan { enable: true, mode: 3, freq: 80.0, bw: 40.0, att: 40.0, hmncs, opts: 0, reference: 1.0, min_ratio: 1.0, lpf, moved: false };
        let two = plan(3, 40.0);
        let three = plan(7, 40.0);
        let two_centres = notch_centres(&two, 100.0, &[], 2000.0);
        let three_centres = notch_centres(&three, 100.0, &[], 2000.0);
        let now = plan_result(&two, &two_centres, 2000.0, &spectrum);
        assert!(now.noise_attenuation_db > 10.0, "{}", now.noise_attenuation_db);
        assert!(now.phase_delay_at_30hz_ms < 8.0, "{}", now.phase_delay_at_30hz_ms);
        // Notching the 3rd harmonic leaves less noise, so the low-pass can rise with the noise no worse.
        let left = residual_power(&two_centres, 40.0, 2000.0, &spectrum);
        assert!(residual_power(&three_centres, 40.0, 2000.0, &spectrum) < left);
        assert!([45.0, 50.0, 55.0, 60.0].iter().any(|lpf| residual_power(&three_centres, *lpf, 2000.0, &spectrum) <= left));
        // A higher low-pass is less delay at 30 Hz.
        let raised = plan_result(&plan(7, 60.0), &three_centres, 2000.0, &spectrum);
        assert!(raised.phase_delay_at_30hz_ms < plan_result(&three, &three_centres, 2000.0, &spectrum).phase_delay_at_30hz_ms);
    }

    /// Target: pseudo-random holds of 0.1 to 0.4 s. Actual: `plant` applied to it sample by sample.
    fn loop_log(message: &str, labels: &str, hz: f64, seconds: f64, mut plant: impl FnMut(f64) -> f64) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, message, "Qff", labels);
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f64 / (1u32 << 24) as f64
        };
        let mut target = 0.0;
        let mut hold = 0usize;
        for i in 0..(hz * seconds) as usize {
            if hold == 0 {
                target = (next() - 0.5) * 120.0;
                hold = (((0.1 + 0.3 * next()) * hz) as usize).max(1);
            }
            hold -= 1;
            let actual = plant(target);
            rate_row(&mut buf, 1_000_000 + (i as f64 * 1e6 / hz) as u64, target as f32, actual as f32);
        }
        buf
    }

    /// A second-order loop: natural frequency `wn_hz`, damping `zeta`.
    fn second_order(hz: f64, wn_hz: f64, zeta: f64) -> impl FnMut(f64) -> f64 {
        let (dt, wn) = (1.0 / hz, 2.0 * std::f64::consts::PI * wn_hz);
        let (mut y, mut v) = (0.0f64, 0.0f64);
        move |target| {
            let out = y;
            for _ in 0..8 {
                let a = wn * wn * (target - y) - 2.0 * zeta * wn * v;
                v += a * dt / 8.0;
                y += v * dt / 8.0;
            }
            out
        }
    }

    #[test]
    fn pid_review_recovers_the_step_response_of_a_known_loop() {
        // zeta 0.4 overshoots by exp(-pi*zeta/sqrt(1-zeta^2)) = 25.4 %.
        let buf = loop_log("RATE", "TimeUS,RDes,R", 400.0, 60.0, second_order(400.0, 8.0, 0.4));
        let out = pid_review_bytes(&buf, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["source"], json!("RATE"));
        let step = &out["step_response"];
        let overshoot = step["overshoot_pct"].as_f64().unwrap();
        assert!((19.0..=32.0).contains(&overshoot), "{step}");
        assert!((step["steady_state"].as_f64().unwrap() - 1.0).abs() < 0.05, "{step}");
        let rise = step["rise_time_ms"].as_f64().unwrap();
        assert!((15.0..=40.0).contains(&rise), "{step}");
        assert!(out["metrics"]["bandwidth_hz"].as_f64().unwrap() > 8.0, "{out}");
        // RATE's desired is before the target filter: no open-loop margin is claimed.
        assert!(out["metrics"]["phase_margin_deg"].is_null());
        assert!(out["margins_unavailable"].as_str().unwrap().contains("PIDR"));
        // No parameters in the log: none are reported, and none are proposed.
        assert_eq!(out["current_params"], json!({}));
        assert_eq!(out["proposed_params"], json!({}));

        let damped = loop_log("RATE", "TimeUS,RDes,R", 400.0, 60.0, second_order(400.0, 8.0, 1.0));
        let calm = pid_review_bytes(&damped, Some("roll"), None, None);
        assert!(calm["step_response"]["overshoot_pct"].as_f64().unwrap() < 5.0, "{calm}");
    }

    #[test]
    fn pid_review_reads_margins_from_the_pid_message() {
        // Open loop K/s with a delay of four samples: crossover at 5 Hz.
        let (hz, k) = (400.0, 2.0 * std::f64::consts::PI * 5.0);
        let mut actual = 0.0f64;
        let mut errors = std::collections::VecDeque::from(vec![0.0f64; 4]);
        let buf = loop_log("PIDR", "TimeUS,Tar,Act", hz, 90.0, move |target| {
            let out = actual;
            errors.push_back(target - actual);
            actual += k * errors.pop_front().unwrap() / hz;
            out
        });
        let out = pid_review_bytes(&buf, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["source"], json!("PIDR"));
        assert!(out["margins_unavailable"].is_null(), "{out}");
        let m = &out["metrics"];
        let crossover = m["gain_crossover_hz"].as_f64().unwrap();
        assert!((4.0..=6.0).contains(&crossover), "{m}");
        // 90 degrees less the delay at 5 Hz: about 70.
        let pm = m["phase_margin_deg"].as_f64().unwrap();
        assert!((60.0..=80.0).contains(&pm), "{m}");
        let gm = m["gain_margin_db"].as_f64().unwrap();
        assert!((9.0..=17.0).contains(&gm), "{m}");
    }

    /// `log` with a parameter only Rover has, so it reads as a rover's.
    fn of_a_rover(mut log: Vec<u8>, params: &[(&str, f32)]) -> Vec<u8> {
        push_fmt(&mut log, 140, "PARM", "QNf", "TimeUS,Name,Value");
        for (name, value) in [("ATC_STR_RAT_P", 0.2f32)].iter().chain(params) {
            log.extend_from_slice(&[HEAD1, HEAD2, 140]);
            log.extend_from_slice(&0u64.to_le_bytes());
            let mut bytes = [0u8; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            log.extend_from_slice(&bytes);
            log.extend_from_slice(&value.to_le_bytes());
        }
        log
    }

    #[test]
    fn pid_review_reads_the_two_loops_of_a_rover() {
        let buf = of_a_rover(loop_log("PIDS", "TimeUS,Tar,Act", 50.0, 120.0, second_order(50.0, 2.5, 0.7)), &[("ATC_STR_RAT_FF", 0.2)]);
        let out = pid_review_bytes(&buf, None, None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!((&out["axis"], &out["controller"], &out["source"], &out["unit"]), (&json!("steering"), &json!("rover"), &json!("PIDS"), &json!("deg/s")));
        let step = &out["step_response"];
        assert!((step["steady_state"].as_f64().unwrap() - 1.0).abs() < 0.1, "{step}");
        // The gains are the ones of this loop, and none are proposed: a feed-forward does most of its work.
        assert!(out["current_params"].get("ATC_STR_RAT_P").is_some(), "{out}");
        assert_eq!(out["proposed_params"], json!({}));
        assert!(out["margins_unavailable"].as_str().unwrap().contains("feed-forward") || out["margins_unavailable"].as_str().unwrap().contains("FF"), "{out}");
        // Another vehicle's loop is refused by name, both ways.
        let no = pid_review_bytes(&buf, Some("roll"), None, None);
        assert!(no["ok"] == json!(false) && no["error"].as_str().unwrap().contains("steering, speed"), "{no}");
        let copter = loop_log("RATE", "TimeUS,RDes,R", 400.0, 60.0, second_order(400.0, 8.0, 0.4));
        assert!(pid_review_bytes(&copter, Some("steering"), None, None)["error"].as_str().unwrap().contains("roll, pitch, yaw"));

        let buf = of_a_rover(loop_log("PIDA", "TimeUS,Tar,Act", 50.0, 240.0, second_order(50.0, 1.0, 0.8)), &[("ATC_SPEED_P", 0.2)]);
        let out = pid_review_bytes(&buf, Some("speed"), None, None);
        assert_eq!((&out["ok"], &out["source"], &out["unit"]), (&json!(true), &json!("PIDA"), &json!("m/s")), "{out}");
        assert!(out["current_params"].get("ATC_SPEED_P").is_some(), "{out}");
        assert!(!out["diagnosis"].to_string().contains("deg/s"), "{out}");
    }

    /// A rover's loop with its terms, 60 s of held turns to both sides or of two speeds. `need` is the output the
    /// vehicle takes per unit it moves, and `ff` what the loop gives for it.
    fn drive_log(message: &str, held: [f64; 2], need: f64, ff: f64) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, message, "Qffffff", "TimeUS,Tar,Act,P,I,D,FF");
        let (mut act, mut integral) = (0.0f64, 0.0f64);
        for k in 0..3000usize {
            let tar = held[(k / 150) % 2];
            let (p, feed) = (0.1 * (tar - act), ff * tar);
            integral += 0.1 * (tar - act) / 50.0;
            buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
            buf.extend_from_slice(&(1_000_000 + k as u64 * 20_000).to_le_bytes());
            for value in [tar, act, p, integral, 0.0, feed] {
                buf.extend_from_slice(&(value as f32).to_le_bytes());
            }
            act += ((p + integral + feed) / need - act) * 0.1;
        }
        buf
    }

    #[test]
    fn a_rovers_feed_forward_is_measured_from_its_turns_and_its_speed() {
        // The steering needs 0.7 per rad/s and the parameter gives 0.2.
        let log = of_a_rover(drive_log("PIDS", [0.6, -0.6], 0.7, 0.2), &[("ATC_STR_RAT_FF", 0.2), ("ATC_STR_RAT_I", 0.1)]);
        let out = pid_review_bytes(&log, Some("steering"), None, None);
        let ff = &out["feed_forward"];
        assert!((ff["measured"].as_f64().unwrap() - 0.7).abs() < 0.05, "{ff}");
        assert_eq!((&ff["in_use"], &ff["far"]), (&json!(0.2), &json!(true)), "{ff}");
        assert!(ff["actual_mean"].as_f64().unwrap() < 0.8 * ff["target_mean"].as_f64().unwrap(), "{ff}");
        let set = &out["proposed_params"];
        assert!((set["ATC_STR_RAT_FF"].as_f64().unwrap() - 0.63).abs() < 0.05, "{set}");
        assert_eq!(set["ATC_STR_RAT_P"], set["ATC_STR_RAT_I"], "{set}");
        let said = out["diagnosis"].to_string();
        assert!(said.contains("ATC_STR_RAT_FF is 0.20") && said.contains("rover-quicktune") && !said.contains("Held turns"), "{said}");
        let found = findings_document(&log);
        assert!(found["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "pid_feed_forward" && f["values"]["changes"].as_array().unwrap().len() == 3), "{}", found["findings"]);

        let steering = responses(&found["calls"], &found["results"]);
        let steering = steering.iter().find(|r| r["axis"] == "steering").unwrap();
        assert!(steering["pace"] == "short" && steering["zone"] == "bad" && steering["reach_pct"].as_f64().unwrap() < 80.0, "{steering}");

        // 10 % of throttle per m/s, and CRUISE_THROTTLE 30 at CRUISE_SPEED 3 says the same: nothing to set.
        let cruise = |throttle: f32| of_a_rover(drive_log("PIDA", [3.0, 4.0], 0.1, throttle as f64 / 300.0), &[("CRUISE_SPEED", 3.0), ("CRUISE_THROTTLE", throttle)]);
        let out = pid_review_bytes(&cruise(30.0), Some("speed"), None, None);
        let ff = &out["feed_forward"];
        assert!((ff["measured"].as_f64().unwrap() - 0.1).abs() < 0.01 && ff["far"] == json!(false), "{ff}");
        assert_eq!(out["proposed_params"], json!({}), "{out}");
        let out = pid_review_bytes(&cruise(90.0), Some("speed"), None, None);
        assert_eq!(out["feed_forward"]["far"], json!(true), "{}", out["feed_forward"]);
        assert!(out["proposed_params"]["CRUISE_THROTTLE"].as_f64().unwrap() < 50.0 && out["current_params"]["CRUISE_THROTTLE"] == json!(90.0), "{out}");

        // Ten seconds of turning are not in a log cut to eight.
        let short = pid_review_bytes(&log, Some("steering"), Some(1_000_000), Some(9_000_000));
        assert!(short["feed_forward"]["seconds"].as_f64().unwrap() < 10.0 && short["feed_forward"]["measured"].is_null(), "{short}");
    }

    /// A log with a rover's steering loop where `act` answers the output: 60 s of turns to both sides.
    fn turn_log(act: impl Fn(usize, f64) -> f64) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "PIDS", "Qffffff", "TimeUS,Tar,Act,P,I,D,FF");
        for k in 0..3000usize {
            let put = if (k / 150) % 2 == 0 { 0.4 } else { -0.4 };
            // The value moves on every record: a loop that repeats its last one does not run.
            let act = act(k, put) * (1.0 + (k % 7) as f64 * 1e-3);
            buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
            buf.extend_from_slice(&(1_000_000 + k as u64 * 20_000).to_le_bytes());
            for value in [put * 2.0, act, 0.0, 0.0, 0.0, put] {
                buf.extend_from_slice(&(value as f32).to_le_bytes());
            }
        }
        of_a_rover(buf, &[("ATC_STR_RAT_FF", 0.5)])
    }

    #[test]
    fn a_rover_that_turns_against_its_steering_gets_no_gains() {
        // Every other third of a second it turns the other way, as a steering servo output does on a rover that pivots.
        let log = turn_log(|k, put| if (k / 17) % 2 == 0 { -put * 2.0 } else { put * 4.0 });
        let out = pid_review_bytes(&log, None, None, None);
        let ff = &out["feed_forward"];
        assert!(ff["against"] == json!(true) && ff["against_pct"].as_f64().unwrap() > 40.0 && ff["measured"].is_null(), "{ff}");
        assert_eq!(out["proposed_params"], json!({}), "{out}");
        let said = out["diagnosis"].to_string();
        assert!(said.contains("against its own steering output") && !said.contains("Held turns"), "{said}");
        let found = findings_document(&log);
        let found = found["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "steering_against").expect("the turn against the steering").clone();
        assert_eq!(found["severity"], json!("warning"), "{found}");

        // Always the other way: the two sides are swapped.
        let said = pid_review_bytes(&turn_log(|_, put| -put * 2.0), None, None, None)["diagnosis"].to_string();
        assert!(said.contains("the left and the right output are swapped"), "{said}");

        // The lag at each change of side is not a fault: a tenth of the time here.
        let ff = pid_review_bytes(&turn_log(|k, put| if k % 150 < 15 { -put * 2.0 } else { put * 2.0 }), None, None, None)["feed_forward"].clone();
        assert!(ff["against"].is_null() && (ff["against_pct"].as_f64().unwrap() - 10.0).abs() < 1.5 && ff["measured"].is_number(), "{ff}");
    }

    #[test]
    fn a_rover_at_its_steering_limit_is_named() {
        // Full steering gives 1 rad/s, and twice that is asked: the turns are cut off, so no feed-forward is measured.
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "PIDS", "Qffffff", "TimeUS,Tar,Act,P,I,D,FF");
        for k in 0..3000usize {
            let side = if (k / 150) % 2 == 0 { 1.0 } else { -1.0 };
            let act = side * (1.0 - (-((k % 150) as f64) / 10.0).exp()) + (k % 7) as f64 * 1e-3;
            buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
            buf.extend_from_slice(&(1_000_000 + k as u64 * 20_000).to_le_bytes());
            for value in [side * 2.0, act, 0.0, 0.0, 0.0, side * 2.2] {
                buf.extend_from_slice(&(value as f32).to_le_bytes());
            }
        }
        let log = of_a_rover(buf, &[("ATC_STR_RAT_FF", 1.1), ("ATC_STR_RAT_MAX", 120.0)]);
        let out = pid_review_bytes(&log, None, None, None);
        let limit = &out["feed_forward"]["at_limit"];
        assert!((limit["reached"].as_f64().unwrap() - 57.0).abs() <= 1.0 && limit["target_mean"].as_f64().unwrap() > 110.0, "{}", out["feed_forward"]);
        assert_eq!(out["proposed_params"], json!({ "ATC_STR_RAT_MAX": limit["reached"] }), "{out}");
        let said = out["diagnosis"].to_string();
        assert!(said.contains("ATC_STR_RAT_MAX is 120") && said.contains("ATC_STR_RAT_MAX 120 → 5") && !said.contains("Held turns") && !said.contains("ATC_STR_RAT_P"), "{said}");
        let found = findings_document(&log);
        assert!(found["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "drive_limit" && f["severity"] == "info"), "{}", found["findings"]);
    }

    #[test]
    fn a_rover_with_no_steering_gains_gets_the_ratio_of_quicktune() {
        let pids = |params: &[(&str, f32)]| {
            let mut buf = Vec::new();
            push_fmt(&mut buf, 129, "PIDS", "Qffffff", "TimeUS,Tar,Act,P,I,D,FF");
            for k in 0..1500usize {
                let side = if (k / 150) % 2 == 0 { 1.0 } else { -1.0 };
                buf.extend_from_slice(&[HEAD1, HEAD2, 129]);
                buf.extend_from_slice(&(1_000_000 + k as u64 * 20_000).to_le_bytes());
                for value in [side * 0.5, side * 0.5 + (k % 7) as f64 * 1e-3, 0.0, 0.0, 0.0, side * 0.5] {
                    buf.extend_from_slice(&(value as f32).to_le_bytes());
                }
            }
            pid_review_bytes(&of_a_rover(buf, params), None, None, None)
        };
        // The feed-forward fits, so nothing but the two zeros is proposed for a change.
        let out = pids(&[("ATC_STR_RAT_FF", 1.0), ("ATC_STR_RAT_MAX", 60.0), ("ATC_STR_RAT_P", 0.0), ("ATC_STR_RAT_I", 0.0)]);
        assert_eq!(out["proposed_params"], json!({ "ATC_STR_RAT_P": 0.5, "ATC_STR_RAT_I": 0.5 }), "{out}");
        assert!(out["diagnosis"].to_string().contains("no turn rate error is corrected"), "{}", out["diagnosis"]);
        let out = pids(&[("ATC_STR_RAT_FF", 1.0), ("ATC_STR_RAT_MAX", 60.0), ("ATC_STR_RAT_P", 0.0), ("ATC_STR_RAT_I", 0.2)]);
        assert_eq!(out["proposed_params"], json!({}), "{out}");
    }

    /// A plane writes PIDS for its nosewheel and a copter PIDA for its vertical acceleration: neither is a rover.
    #[test]
    fn a_nosewheel_does_not_make_a_plane_a_rover() {
        let mut log = loop_log("PIDS", "TimeUS,Tar,Act", 50.0, 20.0, second_order(50.0, 2.5, 0.7));
        push_fmt(&mut log, 140, "PARM", "QNf", "TimeUS,Name,Value");
        assert!(pid_review_bytes(&log, Some("steering"), None, None)["error"].as_str().unwrap().contains("No rover"));
    }

    #[test]
    fn a_rovers_wheels_are_not_the_motors_of_a_multirotor() {
        let omni = [("FRAME_CLASS", 1.0), ("FRAME_TYPE", 1.0), ("MOT_STR_THR_MIX", 0.5), ("SERVO1_FUNCTION", 33.0), ("SERVO2_FUNCTION", 34.0), ("SERVO3_FUNCTION", 35.0)];
        let log = of_a_rover(loop_log("PIDS", "TimeUS,Tar,Act", 50.0, 5.0, second_order(50.0, 2.5, 0.7)), &omni);
        let out = motor_balance_bytes(&log, None, None);
        assert!(out["ok"] == json!(false) && out["error"].as_str().unwrap().contains("rover"), "{out}");
        let parms: BTreeMap<String, f64> = [("SERVO1_FUNCTION", 33.0)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        assert_eq!(motor_outputs(&parms), Some(vec![1]));
        let rover: BTreeMap<String, f64> = [("SERVO1_FUNCTION", 33.0), ("ATC_STR_RAT_P", 0.2)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        assert_eq!(motor_outputs(&rover), Some(vec![]));
    }

    #[test]
    fn pid_review_does_not_invent_a_response_the_log_cannot_hold() {
        let slow = loop_log("RATE", "TimeUS,RDes,R", 10.0, 120.0, second_order(10.0, 1.0, 0.7));
        let out = pid_review_bytes(&slow, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert!(out["step_response"].is_null(), "{out}");
        assert!(out["step_response_unavailable"].as_str().unwrap().contains("10 Hz"), "{out}");
        assert!(out["metrics"]["overshoot_pct"].is_null());
        assert_eq!(out["proposed_params"], json!({}));
        // An empty proposal says why and what would measure it.
        assert!(out["diagnosis"].to_string().contains("LOG_BITMASK bit 0"), "{}", out["diagnosis"]);
        assert_eq!(out["unmeasured"], json!("rate"), "{out}");

        // Actual is noise that ignores the target.
        let mut seed = 7u32;
        let deaf = loop_log("RATE", "TimeUS,RDes,R", 400.0, 30.0, move |_| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            ((seed >> 8) as f64 / (1u32 << 24) as f64 - 0.5) * 40.0
        });
        let out = pid_review_bytes(&deaf, Some("roll"), None, None);
        assert!(out["step_response"].is_null(), "{out}");

        let short = loop_log("RATE", "TimeUS,RDes,R", 400.0, 0.5, second_order(400.0, 8.0, 0.4));
        assert_eq!(pid_review_bytes(&short, Some("roll"), None, None)["ok"], json!(false));
    }

    /// An angle loop around the rate loop, with a disturbance on the rate. `stick` false is a hover:
    /// the desired angle stays at zero and the rate target only reacts to the disturbance.
    fn outer_loop_log(stick: bool) -> Vec<u8> {
        let hz = 400.0;
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        push_fmt(&mut buf, 130, "ATT", "Qf", "TimeUS,DesRoll");
        let mut seed = 99u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f64 / (1u32 << 24) as f64
        };
        let mut plant = second_order(hz, 8.0, 0.4);
        let (mut desired, mut angle, mut gust, mut hold) = (0.0f64, 0.0f64, 0.0f64, 0usize);
        for i in 0..(hz * 90.0) as usize {
            if stick && hold == 0 {
                desired = (next() - 0.5) * 40.0;
                hold = ((0.3 + 0.7 * next()) * hz) as usize;
            }
            hold = hold.saturating_sub(1);
            let target = 6.0 * (desired - angle);
            gust = 0.97 * gust + (next() - 0.5) * 6.0;
            let actual = plant(target) + gust;
            angle += actual / hz;
            let us = 1_000_000 + (i as f64 * 1e6 / hz) as u64;
            rate_row(&mut buf, us, target as f32, actual as f32);
            buf.extend_from_slice(&[HEAD1, HEAD2, 130]);
            buf.extend_from_slice(&(us + 20).to_le_bytes());
            buf.extend_from_slice(&(desired as f32).to_le_bytes());
        }
        buf
    }

    #[test]
    fn pid_review_ties_the_estimate_to_the_desired_angle() {
        let out = pid_review_bytes(&outer_loop_log(true), Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["reference"], json!("ATT.DesRoll"));
        assert!(out["not_measured"].is_null(), "{out}");
        let step = &out["step_response"];
        let overshoot = step["overshoot_pct"].as_f64().unwrap();
        assert!((17.0..=34.0).contains(&overshoot), "{step}");
        assert!((step["steady_state"].as_f64().unwrap() - 1.0).abs() < 0.08, "{step}");

        // A hover: the target only follows the vehicle. Nothing is measured, and nothing is proposed.
        let hover = pid_review_bytes(&outer_loop_log(false), Some("roll"), None, None);
        assert_eq!(hover["ok"], json!(true), "{hover}");
        assert!(hover["not_measured"].is_string(), "{hover}");
        assert!(hover["step_response"].is_null(), "{hover}");
        assert!(hover["metrics"]["bandwidth_hz"].is_null(), "{hover}");
        assert_eq!(hover["frequency_response"], json!([]));
        assert_eq!(hover["proposed_params"], json!({}));
        assert_eq!(pid_picture_bytes(&outer_loop_log(false), &json!({ "axis": "roll" }))["ok"], json!(false));
    }

    #[test]
    fn pid_review_rejects_a_target_that_follows_the_vehicle() {
        // The same hover without ATT: the target itself is the reference, and the estimate is the
        // outer loop backwards, gain rising with frequency at -90°.
        let mut buf = Vec::new();
        push_fmt(&mut buf, 129, "RATE", "Qff", "TimeUS,RDes,R");
        let hz = 400.0;
        let mut seed = 5u32;
        let (mut angle, mut gust) = (0.0f64, 0.0f64);
        let mut plant = second_order(hz, 8.0, 0.4);
        for i in 0..(hz * 60.0) as usize {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            gust = 0.97 * gust + ((seed >> 8) as f64 / (1u32 << 24) as f64 - 0.5) * 6.0;
            let target = -6.0 * angle;
            let actual = plant(target) + gust;
            angle += actual / hz;
            rate_row(&mut buf, 1_000_000 + (i as f64 * 1e6 / hz) as u64, target as f32, actual as f32);
        }
        let out = pid_review_bytes(&buf, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert!(out["reference"].is_null());
        assert!(out["not_measured"].is_string(), "{out}");
        assert!(out["step_response"].is_null(), "{out}");
        assert_eq!(out["proposed_params"], json!({}));

        // frf is the same estimate, and it gives the same answer for the same pair.
        let frf = frf_bytes(&buf, "RATE", "R", None, None);
        assert_eq!(frf["ok"], json!(true), "{frf}");
        assert!(frf["not_measured"].is_string(), "{frf}");
        assert_eq!(frf["bins"], json!([]));
        assert!(frf["bandwidth_hz"].is_null());
    }

    fn pid_parm(buf: &mut Vec<u8>, name: &str, value: f32) {
        buf.extend_from_slice(&[HEAD1, HEAD2, 140]);
        buf.extend_from_slice(&1000u64.to_le_bytes());
        let mut bytes = [0u8; 16];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        buf.extend_from_slice(&bytes);
        buf.extend_from_slice(&value.to_le_bytes());
    }

    /// A copter's rate loop as ArduPilot runs it, on a frame that turns torque into rate with a motor lag and a delay.
    /// The gains are P, I, D; the D filter is at 20 Hz. `target_filter_hz` filters the target inside the loop.
    fn flown_loop(gains: [f64; 3], target_filter_hz: Option<f64>) -> impl FnMut(f64) -> f64 {
        let dt = 1.0 / 400.0;
        let alpha = move |hz: f64| dt / (dt + 1.0 / (2.0 * std::f64::consts::PI * hz));
        let (mut rate, mut motor, mut sum, mut slope, mut last, mut aim) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let mut delay = std::collections::VecDeque::from(vec![0.0f64; 3]);
        move |target| {
            let out = rate;
            aim += (target - aim) * target_filter_hz.map_or(1.0, alpha);
            let error = aim - rate;
            sum += gains[1] * error * dt;
            slope += ((error - last) / dt - slope) * alpha(20.0);
            last = error;
            delay.push_back(gains[0] * error + sum + gains[2] * slope);
            motor += (delay.pop_front().unwrap() - motor) * dt / 0.04;
            rate += 300.0 * motor * dt;
            out
        }
    }

    fn flown_log(message: &str, labels: &str, gains: [f64; 3], target_filter_hz: Option<f64>) -> Value {
        let mut buf = loop_log(message, labels, 400.0, 90.0, flown_loop(gains, target_filter_hz));
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        for (name, value) in [("P", gains[0]), ("I", gains[1]), ("D", gains[2]), ("FLTD", 20.0), ("FLTT", target_filter_hz.unwrap_or(0.0))] {
            pid_parm(&mut buf, &format!("ATC_RAT_RLL_{name}"), value as f32);
        }
        pid_review_bytes(&buf, Some("roll"), None, None)
    }

    #[test]
    fn pid_review_proposes_gains_whose_result_it_calculates() {
        let gain = |res: &Value, from: &str, name: &str| res[from].get(format!("ATC_RAT_RLL_{name}")).and_then(Value::as_f64);
        let over = |res: &Value| res["metrics"]["overshoot_pct"].as_f64().unwrap();
        // Too much P, too much D (it swings fast, and less P alone would not help), and the same loop read from RATE.
        for (message, labels, gains, filter) in [
            ("PIDR", "TimeUS,Tar,Act", [0.16, 0.1, 0.002], None),
            ("PIDR", "TimeUS,Tar,Act", [0.06, 0.06, 0.0125], None),
            ("RATE", "TimeUS,RDes,R", [0.16, 0.1, 0.002], Some(20.0)),
        ] {
            let flown = flown_log(message, labels, gains, filter);
            assert_eq!(flown["pace"], json!("swings"), "{gains:?}: {}", flown["metrics"]);
            let predicted = flown["predicted"]["overshoot_pct"].as_f64().unwrap_or_else(|| panic!("{gains:?}: {}", flown["diagnosis"]));
            let next = ["P", "I", "D"].map(|name| gain(&flown, "proposed_params", name).or(gain(&flown, "current_params", name)).unwrap());
            // One step only lowers, by 30 % at most.
            for (to, from) in next.iter().zip(gains) {
                assert!(*to <= from * 1.001 && *to >= from * 0.695, "{gains:?} → {next:?}");
            }
            // The next flight with those gains answers as calculated.
            let after = flown_log(message, labels, next, filter);
            assert!((over(&after) - predicted).abs() < 6.0, "{gains:?} → {next:?}: was {}, calculated {predicted}, flown {}", over(&flown), over(&after));
            assert!(over(&after) < over(&flown) * 0.9, "{gains:?} → {next:?}: {} → {}", over(&flown), over(&after));
            assert!(flown["diagnosis"].to_string().contains("the calculated overshoot is"), "{}", flown["diagnosis"]);
        }
        // With the gains it has, the calculated response is the measured one.
        let sound = flown_log("PIDR", "TimeUS,Tar,Act", [0.06, 0.05, 0.002], None);
        assert_eq!(sound["pace"], json!("sound"), "{}", sound["metrics"]);
        assert!(proposed_changes(&sound).is_empty() && sound["predicted"].is_null(), "{sound}");
        // A log without the D filter cannot carry the calculation, and the review says so instead of guessing.
        let mut buf = loop_log("PIDR", "TimeUS,Tar,Act", 400.0, 90.0, flown_loop([0.16, 0.1, 0.002], None));
        push_fmt(&mut buf, 140, "PARM", "QNf", "TimeUS,Name,Value");
        pid_parm(&mut buf, "ATC_RAT_RLL_P", 0.16);
        pid_parm(&mut buf, "ATC_RAT_RLL_D", 0.002);
        let out = pid_review_bytes(&buf, Some("roll"), None, None);
        assert_eq!(out["no_proposal"], json!("gains"), "{out}");
        assert_eq!(out["proposed_params"], json!({}));
    }

    #[test]
    fn an_oscillation_is_a_narrow_line_and_not_noise() {
        // Gyro noise through the filters a copter has, five minutes of it at both logging rates.
        let noise = |fs: f64, low_pass: f64, seed: u32| -> Vec<(u64, f64, f64)> {
            let mut seed = seed;
            let mut next = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 8) as f64 / (1u32 << 24) as f64 - 0.5
            };
            let k = 1.0 - (-2.0 * std::f64::consts::PI * low_pass / fs).exp();
            let (mut a, mut b) = (0.0f64, 0.0f64);
            let raw: Vec<f64> = (0..(fs * 300.0) as usize).map(|_| {
                a += ((next() + next() + next()) - a) * k;
                b += (a - b) * k;
                b
            }).collect();
            let rms = (raw.iter().map(|v| v * v).sum::<f64>() / raw.len() as f64).sqrt();
            raw.iter().enumerate().map(|(i, v)| (1_000_000 + (i as f64 * 1e6 / fs) as u64, 0.0, v * 5.0 / rms)).collect()
        };
        for fs in [100.0, 400.0] {
            for low_pass in [12.0, 20.0, 40.0] {
                for seed in [3, 77, 4242] {
                    let found = pid_oscillation(&noise(fs, low_pass, seed), &[]);
                    assert!(found.is_none(), "{fs} Hz log, {low_pass} Hz filter: {found:?}");
                }
            }
            // Ten seconds of 14 Hz in it, 24 deg/s peak to peak, from the second minute.
            let mut shaking = noise(fs, 20.0, 5);
            for row in shaking.iter_mut().filter(|row| (61_000_000..71_000_000).contains(&row.0)) {
                row.2 += 12.0 * (2.0 * std::f64::consts::PI * 14.0 * row.0 as f64 / 1e6).sin();
            }
            let line = pid_oscillation(&shaking, &[]).expect("the oscillation");
            assert!((line.hz - 14.0).abs() < 0.4, "{line:?}");
            assert!((18.0..=30.0).contains(&line.swing), "{line:?}");
            assert!(line.start_us > 55_000_000 && line.end_us < 77_000_000, "{line:?}");
            // The same line during a System ID run is the test signal.
            assert!(pid_oscillation(&shaking, &[(60_000_000, 72_000_000)]).is_none());
        }
    }

    #[test]
    fn pid_review_reads_the_loops_of_a_plane_and_a_quadplane() {
        // A plane names its roll rate gains RLL_RATE_ and logs the loop in PIDR.
        let mut plane = loop_log("PIDR", "TimeUS,Tar,Act", 50.0, 240.0, second_order(50.0, 2.0, 0.5));
        push_fmt(&mut plane, 140, "PARM", "QNf", "TimeUS,Name,Value");
        pid_parm(&mut plane, "RLL_RATE_P", 0.08);
        pid_parm(&mut plane, "RLL_RATE_FF", 0.35);
        let out = pid_review_bytes(&plane, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["controller"], json!("fixed wing"));
        assert!(out["current_params"]["RLL_RATE_P"].is_number(), "{out}");
        assert!(out["current_params"].get("ATC_RAT_RLL_P").is_none());
        // zeta 0.5 overshoots by 16 %. The step is read over one second on a wing.
        let step = &out["step_response"];
        assert!((8.0..=25.0).contains(&step["overshoot_pct"].as_f64().unwrap()), "{out}");
        assert!(step["points"].as_array().unwrap().last().unwrap()["t_ms"].as_f64().unwrap() > 900.0, "{step}");
        // No gain change is proposed for a fixed-wing loop, and no open-loop margin is claimed.
        assert_eq!(out["proposed_params"], json!({}));
        assert!(out["metrics"]["phase_margin_deg"].is_null());

        // ArduPlane 4.0 has the same loop with its gains in RLL2SRV_. It is not a copter.
        let mut old = loop_log("PIDR", "TimeUS,Tar,Act", 50.0, 240.0, second_order(50.0, 2.0, 0.5));
        push_fmt(&mut old, 140, "PARM", "QNf", "TimeUS,Name,Value");
        pid_parm(&mut old, "RLL2SRV_TCONST", 0.5);
        pid_parm(&mut old, "RLL2SRV_P", 1.0);
        let out = pid_review_bytes(&old, Some("roll"), None, None);
        assert_eq!((&out["ok"], &out["controller"]), (&json!(true), &json!("fixed wing")), "{out}");
        assert_eq!(out["current_params"]["RLL2SRV_P"], json!(1.0), "{out}");
        assert_eq!(out["proposed_params"], json!({}), "{out}");

        // A quadplane holds both. Its VTOL loop is in PIQR, with the Q_A_RAT_ gains.
        let mut quad = loop_log("PIQR", "TimeUS,Tar,Act", 400.0, 60.0, second_order(400.0, 8.0, 0.4));
        push_fmt(&mut quad, 140, "PARM", "QNf", "TimeUS,Name,Value");
        pid_parm(&mut quad, "RLL_RATE_P", 0.08);
        pid_parm(&mut quad, "Q_A_RAT_RLL_P", 0.12);
        let out = pid_review_bytes(&quad, Some("roll"), None, None);
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["controller"], json!("quadplane VTOL"));
        assert_eq!(out["source"], json!("PIQR"));
        assert!(out["current_params"]["Q_A_RAT_RLL_P"].is_number(), "{out}");
    }

    #[test]
    fn filter_review_answers_when_the_log_has_no_gyro_batches() {
        // RATE is the gyro after the filters, whatever its rate: an 80 Hz line in it is what they let through, and a
        // notch must not follow it.
        let mut slow = Vec::new();
        push_fmt(&mut slow, 129, "RATE", "Qff", "TimeUS,RDes,R");
        for i in 0..1000u64 {
            let t = i as f64 / 400.0;
            rate_row(&mut slow, 1_000_000 + i * 2_500, 0.0, (2.0 * std::f64::consts::PI * 80.0 * t).sin() as f32);
        }
        let out = filter_review_bytes(&slow, None, None);
        assert_eq!(out["ok"], json!(false), "{out}");
        assert!(out["error"].as_str().unwrap().starts_with("No gyro vibration data in this log") && out.get("proposed_params").is_none(), "{out}");

        let empty = filter_review_bytes(&slow[..89], None, None);
        assert_eq!(empty["ok"], json!(false), "{empty}");
    }

    #[test]
    fn pid_response_charts_are_step_and_bode() {
        let buf = loop_log("RATE", "TimeUS,RDes,R", 400.0, 60.0, second_order(400.0, 8.0, 0.4));
        let step = pid_picture_bytes(&buf, &json!({ "axis": "roll", "slug": "roll-step" }));
        assert_eq!(step["ok"], json!(true), "{step}");
        assert_eq!(step["chart"]["x_label"], json!("ms"));
        assert_eq!(step["chart"]["slug"], json!("roll-step"));
        let names: Vec<&str> = step["chart"]["axes"][0]["lines"].as_array().unwrap().iter().map(|line| line["name"].as_str().unwrap()).collect();
        assert_eq!(&names[..5], &["target −10 %", "target +10 %", "roll −1σ", "roll +1σ", "target"]);
        // The legend carries the overshoot and the rise time.
        assert!(names[5].starts_with("roll · +") && names[5].ends_with(" ms"), "{names:?}");
        let lines = step["chart"]["axes"][0]["lines"].as_array().unwrap();
        assert_eq!(lines[1]["fill"], json!(true));
        assert_eq!(lines[3]["quiet"], json!(true));
        assert_eq!(step["axes"][0]["established"], json!(true), "{step}");
        assert!(lines[5].get("dash").is_none());
        assert!(step["axes"][0]["overshoot_pct"].as_f64().unwrap() > 15.0, "{step}");

        // RATE in this log has no pitch or yaw columns: all draws roll and names the rest.
        let all = pid_picture_bytes(&buf, &json!({}));
        assert_eq!(all["axes"].as_array().unwrap().len(), 1, "{all}");
        assert_eq!(all["missing"].as_array().unwrap().len(), 2, "{all}");

        let bode = pid_picture_bytes(&buf, &json!({ "kind": "bode", "axis": "roll" }));
        assert_eq!(bode["ok"], json!(true), "{bode}");
        assert_eq!(bode["chart"]["x_log"], json!(true));
        assert_eq!(bode["chart"]["stack"], json!(true));
        let gain = bode["chart"]["axes"][0]["lines"].as_array().unwrap();
        assert_eq!(gain[2]["name"], json!("target"));
        // zeta 0.4 has a resonance of about +2.7 dB below its natural frequency of 8 Hz.
        let label = gain[3]["name"].as_str().unwrap();
        assert!(label.starts_with("roll · peak +") && label.contains(" · −3 dB at "), "{label}");
        let peak = bode["axes"][0]["peak_gain_db"].as_f64().unwrap();
        assert!((1.5..=4.0).contains(&peak), "{bode}");
        assert_eq!(bode["chart"]["axes"][1]["lines"][0]["name"], json!("roll phase"));
        assert_eq!(bode["chart"]["axes"][1]["dtick"], json!(45));
        // The line stops where the measurement stops.
        let x = gain[3]["x"].as_array().unwrap();
        assert!(gain[3]["y"].as_array().unwrap().last().unwrap().is_number());
        assert_eq!(gain[0]["x"][1], x[x.len() - 1]);
        assert!(bode["axes"][0]["bandwidth_hz"].as_f64().unwrap() > 8.0, "{bode}");

        assert_eq!(pid_picture_bytes(&buf, &json!({ "kind": "nyquist" }))["ok"], json!(false));
        assert_eq!(pid_picture_bytes(&buf, &json!({ "axis": "pitch" }))["ok"], json!(false));
    }

    #[test]
    fn pid_review_runs_on_real_logs_if_present() {
        // ARDULOOPS_PID_LOGS names a folder of folders of .bin files. Without it the test does nothing.
        let Some(dir) = std::env::var_os("ARDULOOPS_PID_LOGS") else { return };
        let Ok(cases) = std::fs::read_dir(dir) else { return };
        for case in cases.flatten() {
            let Ok(files) = std::fs::read_dir(case.path()) else { continue };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                    continue;
                }
                let bytes = std::fs::read(&path).unwrap();
                for axis in ["roll", "pitch", "yaw"] {
                    // ARDULOOPS_PID_START_S and ARDULOOPS_PID_END_S bound the interval, in seconds of TimeUS.
                    let bound = |var: &str| std::env::var(var).ok().and_then(|v| v.parse::<f64>().ok()).map(|s| (s * 1e6) as u64);
                    let res = pid_review_bytes(&bytes, Some(axis), bound("ARDULOOPS_PID_START_S"), bound("ARDULOOPS_PID_END_S"));
                    let mut brief = res.clone();
                    if let Some(obj) = brief.as_object_mut() {
                        for key in ["note", "suggested_chart", "key_intervals", "best_step_interval", "frequency_response"] {
                            obj.remove(key);
                        }
                    }
                    if let Some(step) = brief.get_mut("step_response").and_then(Value::as_object_mut) {
                        step.remove("points");
                    }
                    println!("REAL {} {axis}: {brief}", path.file_name().unwrap().to_string_lossy());
                    // A margin is either measured or null, never a placeholder.
                    if res["ok"] == json!(true) && res["source"] == json!("RATE") {
                        assert!(res["metrics"]["phase_margin_deg"].is_null(), "{res}");
                    }
                }
            }
        }
    }

    fn arm_row(buf: &mut Vec<u8>, us: u64, armed: u8) {
        buf.extend_from_slice(&[HEAD1, HEAD2, 10]);
        buf.extend_from_slice(&us.to_le_bytes());
        buf.push(armed);
        buf.extend_from_slice(&0u32.to_le_bytes());
    }

    fn err_row(buf: &mut Vec<u8>, us: u64, subsystem: u8, code: u8) {
        buf.extend_from_slice(&[HEAD1, HEAD2, 11, ]);
        buf.extend_from_slice(&us.to_le_bytes());
        buf.extend_from_slice(&[subsystem, code]);
    }

    fn gps_row(buf: &mut Vec<u8>, us: u64, lat: f64, lng: f64, week: u16) {
        buf.extend_from_slice(&[HEAD1, HEAD2, 12]);
        buf.extend_from_slice(&us.to_le_bytes());
        buf.extend_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
        buf.extend_from_slice(&((lng * 1e7).round() as i32).to_le_bytes());
        buf.extend_from_slice(&week.to_le_bytes());
        buf.extend_from_slice(&1000u32.to_le_bytes());
    }

    #[test]
    fn audit_reads_the_board_voltage_from_powr() {
        // Without POWR the board voltage is not measured, and no value stands in for it.
        let bare = audit_bytes(&flight_log());
        assert_eq!(bare["ok"], json!(true), "{bare}");
        assert!(bare["power"]["vcc_min"].is_null(), "{bare}");
        assert_eq!(bare["power"]["status"], json!("not measured"));

        // Armed from 1 s to 5 s. 4.52 V is inside the 4.3..5.8 V ArduPilot arms in.
        let powr = |extra: &[(u64, f64, f64)]| {
            let (mut head, phases) = phase_log(1_000_000, None, None, 5_000_000);
            push_fmt(&mut head, 60, "POWR", "QffHHB", "TimeUS,Vcc,VServo,Flags,AccFlags,Safety");
            let mut rows: Vec<(u64, Vec<u8>)> = [5.02, 4.98, 4.52, 5.0].into_iter().enumerate().map(|(i, vcc)| {
                let us = 2_000_000 + i as u64 * 100_000;
                row_at(us, 60, "QffHHB", &[us as f64, vcc, 5.0, 0.0, 0.0, 0.0])
            }).collect();
            rows.extend(extra.iter().map(|&(us, vcc, flags)| row_at(us, 60, "QffHHB", &[us as f64, vcc, 5.0, flags, flags, 0.0])));
            audit_bytes(&assemble(head, phases, rows))
        };
        let in_range = powr(&[]);
        assert_eq!(in_range["power"]["vcc_min"], json!(4.52), "{in_range}");
        assert_eq!(in_range["power"]["status"], json!("healthy"), "{in_range}");
        assert!(issue_messages(&in_range).iter().all(|m| !m.starts_with("Board voltage")), "{in_range}");

        // On USB power (Flags bit 4) and after disarming the voltage is not the flight's.
        // A peripheral over-current flag (bit 8) while armed is a warning of its own.
        let out = powr(&[(2_500_000, 4.2, 0.0), (2_600_000, 3.9, 4.0), (2_700_000, 5.0, 8.0), (6_000_000, 3.5, 0.0)]);
        assert_eq!(out["power"]["vcc_min"], json!(4.2), "{out}");
        assert_eq!(out["power"]["status"], json!("critical"));
        assert_eq!(out["power"]["overcurrent_records"], json!(1), "{out}");
        let issues = out["verdict"]["issues"].as_array().unwrap();
        assert!(issues.iter().any(|issue| issue["category"] == json!("power") && issue["severity"] == json!("critical")
            && issue["message"].as_str().unwrap().contains("fell to 4.20 V at TimeUS 2500000 while armed, outside the 4.3..5.8 V")), "{out}");
        assert!(issue_messages(&out).iter().any(|m| m.starts_with("Peripheral supply over-current flagged in 1 POWR record(s)")), "{out}");
        assert_eq!(out["key_intervals"]["power_dip"]["min_vcc_v"], json!(4.2), "{out}");
    }

    fn flight_log() -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut buf, 11, "ERR", "QBB", "TimeUS,Subsys,ECode");
        push_fmt(&mut buf, 12, "GPS", "QLLHI", "TimeUS,Lat,Lng,GWk,GMS");
        push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut buf, 13, 500_000, "ArduCopter V4.8.0-dev (113108bd)");
        push_qz(&mut buf, 13, 600_000, "DAKEFPVH743 004B0039 30365107 33363732");
        gps_row(&mut buf, 900_000, 50.45, 30.52, 2390);
        arm_row(&mut buf, 1_000_000, 1);
        gps_row(&mut buf, 2_000_000, 50.45 + 0.001, 30.52 + 0.001, 2390);
        err_row(&mut buf, 3_000_000, 6, 1);
        err_row(&mut buf, 3_500_000, 12, 1);
        err_row(&mut buf, 3_600_000, 16, 0);
        arm_row(&mut buf, 5_000_000, 0);
        buf
    }

    #[test]
    fn scan_counts_armed_time_flights_and_flags() {
        let (scan, _) = scan_bytes(&flight_log());
        assert_eq!(scan["armed_s"], json!(4.0), "{scan}");
        assert_eq!(scan["flights"], json!(1));
        let kinds: Vec<_> = scan["flags"].as_array().unwrap().iter().map(|f| f["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, vec!["crash", "batt"], "a resolved ERR (code 0) is not a flag");
    }

    /// The usual log of LOG_DISARMED 0: the file opens at the arming and holds only the disarm.
    #[test]
    fn a_log_that_opens_armed_is_a_flight() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut buf, 13, 1_000_000, "ArduCopter V4.8.0-dev (113108bd)");
        arm_row(&mut buf, 59_000_000, 0);
        arm_row(&mut buf, 70_000_000, 1);
        arm_row(&mut buf, 80_000_000, 0);
        push_qz(&mut buf, 13, 90_000_000, "end");
        let (scan, _) = scan_bytes(&buf);
        assert_eq!((&scan["armed_s"], &scan["flights"]), (&json!(68.0), &json!(2)), "{scan}");
        let audit = audit_bytes(&buf);
        assert_eq!(audit["flight"]["armed_duration_s"], json!(68.0), "the table and the audit agree");
    }

    #[test]
    fn arming_and_disarming_on_the_ground_is_not_a_flight() {
        let log = |events: &[(u64, u8)]| {
            let mut buf = Vec::new();
            push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
            push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
            push_fmt(&mut buf, 14, "EV", "QB", "TimeUS,Id");
            push_qz(&mut buf, 13, 1_000_000, "ArduCopter V4.8.0-dev (113108bd)");
            for (us, id) in events {
                buf.extend_from_slice(&[0xA3, 0x95, 14]);
                buf.extend_from_slice(&us.to_le_bytes());
                buf.push(*id);
                if *id == 10 || *id == 11 {
                    arm_row(&mut buf, *us, u8::from(*id == 10));
                }
            }
            let (scan, _) = scan_bytes(&buf);
            (scan["armed_s"].clone(), scan["flights"].clone())
        };
        assert_eq!(log(&[(4_000_000, 11)]), (json!(3.0), json!(0)), "three seconds of idle, then a disarm");
        assert_eq!(log(&[(3_000_000, 28), (60_000_000, 18), (61_000_000, 11)]), (json!(60.0), json!(1)));
        assert_eq!(log(&[(60_000_000, 18), (61_000_000, 11)]), (json!(60.0), json!(1)), "a file that opens in the air");
        assert_eq!(log(&[(2_000_000, 10), (4_000_000, 11), (10_000_000, 10), (12_000_000, 28), (39_000_000, 18), (40_000_000, 11)]), (json!(32.0), json!(1)));
    }

    #[test]
    fn a_log_without_arming_records_says_what_it_knows() {
        let log = |disarmed: f32, events: &[(u64, u8)], end: u64| {
            let mut buf = Vec::new();
            push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
            push_fmt(&mut buf, 11, "PARM", "QNf", "TimeUS,Name,Value");
            push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
            push_fmt(&mut buf, 14, "EV", "QB", "TimeUS,Id");
            push_qz(&mut buf, 13, 1_000_000, "ArduCopter V4.8.0-dev (113108bd)");
            buf.extend_from_slice(&[0xA3, 0x95, 11]);
            buf.extend_from_slice(&1_000_000u64.to_le_bytes());
            let mut name = [0u8; 16];
            name[..12].copy_from_slice(b"LOG_DISARMED");
            buf.extend_from_slice(&name);
            buf.extend_from_slice(&disarmed.to_le_bytes());
            for (us, id) in events {
                buf.extend_from_slice(&[0xA3, 0x95, 14]);
                buf.extend_from_slice(&us.to_le_bytes());
                buf.push(*id);
            }
            push_qz(&mut buf, 13, end, "end");
            let (scan, _) = scan_bytes(&buf);
            (scan["armed_s"].clone(), scan["flights"].clone())
        };
        assert_eq!(log(0.0, &[(5_000_000, 15), (8_000_000, 28)], 65_000_000), (json!(60.0), json!(1)), "power lost in the air");
        assert_eq!(log(0.0, &[], 16_000_000), (json!(0.0), json!(0)), "a refused arming");
        assert_eq!(log(0.0, &[], 61_000_000), (Value::Null, Value::Null), "nothing says whether it was armed");
        assert_eq!(log(1.0, &[], 61_000_000), (json!(0.0), json!(0)), "logging while disarmed");
    }

    /// Power lost in the air: no disarm at all.
    #[test]
    fn a_log_that_ends_armed_counts_to_its_end() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut buf, 13, 1_000_000, "ArduCopter V4.8.0-dev (113108bd)");
        arm_row(&mut buf, 5_000_000, 1);
        push_qz(&mut buf, 13, 35_000_000, "last");
        assert_eq!(scan_bytes(&buf).0["armed_s"], json!(30.0));
        assert_eq!(audit_bytes(&buf)["flight"]["armed_duration_s"], json!(30.0));
    }

    #[test]
    fn a_boot_without_arming_is_never_armed() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
        push_qz(&mut buf, 13, 500_000, "ArduCopter V4.8.0-dev (113108bd)");
        let (scan, _) = scan_bytes(&buf);
        assert_eq!(scan["flights"], json!(0));
        assert_eq!(scan["armed_s"], json!(0.0));
    }

    #[test]
    fn a_rover_that_needs_no_arming_is_armed_from_the_start() {
        let of = |require: f32| {
            let mut buf = Vec::new();
            push_fmt(&mut buf, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
            push_fmt(&mut buf, 13, "MSG", "QZ", "TimeUS,Message");
            let mut buf = of_a_rover(buf, &[("ARMING_REQUIRE", require)]);
            push_qz(&mut buf, 13, 1_000_000, "ArduRover V4.6.2 (113108bd)");
            push_qz(&mut buf, 13, 61_000_000, "Throttle armed");
            buf
        };
        let (scan, _) = scan_bytes(&of(0.0));
        assert!(scan["flights"] == json!(1) && scan["armed_s"].as_f64().unwrap() >= 60.0, "{scan}");
        let flight = audit_bytes(&of(0.0))["flight"].clone();
        assert!(flight["armed_detected"] == json!(true) && flight["phases"] == json!("armed") && flight["armed_duration_s"].as_f64().unwrap() >= 60.0, "{flight}");
        let (scan, _) = scan_bytes(&of(1.0));
        assert_eq!((&scan["flights"], &scan["armed_s"]), (&json!(0), &json!(0.0)), "{scan}");
        assert_eq!(audit_bytes(&of(1.0))["flight"]["armed_detected"], json!(false));
        let bot = audit_bytes(&of_a_rover(of(1.0), &[("FRAME_CLASS", 3.0)]));
        assert_eq!(bot["hardware"]["frame"], json!("Balance bot (FRAME_CLASS 3)"), "{}", bot["hardware"]);
    }

    #[test]
    fn values_the_firmware_writes_at_boot_are_not_changes() {
        let set = |p: f64, boot: f64| -> BTreeMap<String, f64> {
            [("ATC_RAT_RLL_P", p), ("BARO1_GND_PRESS", 101287.0 + boot), ("STAT_BOOTCNT", boot), ("INS_GYROFFS_X", 0.001 * boot), ("INS_GYR2OFFS_Z", 0.002 * boot), ("INS4_GYROFFS_Y", 0.003 * boot)]
                .map(|(name, value)| (name.to_string(), value)).into()
        };
        let changes = param_changes(&set(0.135, 4.0), &set(0.15, 5.0));
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["name"], json!("ATC_RAT_RLL_P"));
    }

    #[test]
    fn a_learned_hover_throttle_is_not_a_change_the_user_made() {
        let set = |hover: f64, learn: f64| -> BTreeMap<String, f64> { [("MOT_THST_HOVER".to_string(), hover), ("MOT_HOVER_LEARN".to_string(), learn)].into() };
        assert!(made_changes(&set(0.153, 2.0), &set(0.156, 2.0)).is_empty());
        assert_eq!(made_changes(&set(0.153, 0.0), &set(0.2, 0.0))[0]["name"], json!("MOT_THST_HOVER"));
        assert_eq!(param_changes(&set(0.153, 2.0), &set(0.156, 2.0)).len(), 1, "the assistant's list still has it");
    }

    #[test]
    fn two_logs_give_what_differs_between_the_flights() {
        let set = |rows: &[(&str, f64)]| -> BTreeMap<String, f64> { rows.iter().map(|(name, value)| (name.to_string(), *value)).collect() };
        let before = set(&[("ATC_RAT_RLL_P", 0.135), ("ATC_RAT_RLL_D", 0.0036), ("INS_HNTCH_FREQ", 80.0), ("INS_GYROFFS_X", 0.01), ("OLD_NAME", 1.0)]);
        let after = set(&[("ATC_RAT_RLL_P", 0.15), ("ATC_RAT_RLL_D", 0.0036), ("INS_HNTCH_FREQ", 95.0), ("INS_GYROFFS_X", 0.02)]);
        let out = parm_between(&before, &after, &[]);
        assert_eq!(out["params"], json!([{"name": "ATC_RAT_RLL_P", "from": 0.135, "to": 0.15}, {"name": "INS_HNTCH_FREQ", "from": 80.0, "to": 95.0}]));
        assert_eq!((&out["differ"], &out["only_in_compare"], &out["only_in_file"]), (&json!(2), &json!(1), &json!(0)));
        assert_eq!(parm_between(&before, &after, &["INS_*".to_string()])["differ"], json!(1));
        assert_eq!(parm_between(&BTreeMap::new(), &after, &[])["ok"], json!(false));
    }

    #[test]
    fn share_moves_home_to_zero_shifts_the_date_and_clears_the_serial() {
        let original = flight_log();
        let mut copy = original.clone();
        anonymise(&mut copy, &ShareOptions { location: true, date: true, board: true, messages: false });
        assert_eq!(copy.len(), original.len(), "fields are rewritten in place");
        let formats = parse_formats(&copy);
        let mut fixes = Vec::new();
        let mut texts = Vec::new();
        let mut incomplete = false;
        walk(&copy, &formats, |fmt, _, values| {
            if fmt.name == "GPS" {
                fixes.push((field_f64(fmt, values, "Lat").unwrap(), field_f64(fmt, values, "Lng").unwrap(), field_u64(fmt, values, "GWk").unwrap()));
            }
            if fmt.name == "MSG" {
                texts.push(field_str(fmt, values, "Message").unwrap_or_default());
            }
        }, &mut incomplete);
        assert_eq!((fixes[0].0, fixes[0].1), (0.0, 0.0), "home is at 0 N 0 E");
        assert!((fixes[1].0 - 0.001).abs() < 1e-6, "north offset kept");
        let east = 0.001 * 50.45f64.to_radians().cos();
        assert!((fixes[1].1 - east).abs() < 1e-6, "east offset kept in metres");
        assert_eq!(fixes[0].2, SHARE_WEEK);
        assert_eq!(texts[0], "ArduCopter V4.8.0-dev (113108bd)", "the firmware line stays");
        assert_eq!(texts[1], "DAKEFPVH743 00000000 00000000 00000000");
    }

    /// A log with GPS home at 50.45 N 30.52 E and one more message of `name` holding `points` (lat, lng)
    /// pairs. `units` adds FMTU for every type, as current firmware writes it.
    fn coord_log(name: &str, format: &str, labels: &str, values: &[(i32, i32)], units: Option<&str>) -> Vec<u8> {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 116, "FMTU", "QBNN", "TimeUS,FmtType,UnitIds,MultIds");
        push_fmt(&mut buf, 12, "GPS", "QLLHI", "TimeUS,Lat,Lng,GWk,GMS");
        push_fmt(&mut buf, 40, name, format, labels);
        let fmtu = |buf: &mut Vec<u8>, type_id: u8, codes: &str| {
            buf.extend_from_slice(&[HEAD1, HEAD2, 116]);
            buf.extend_from_slice(&0u64.to_le_bytes());
            buf.push(type_id);
            for text in [codes, ""] {
                let mut ids = [0u8; 16];
                ids[..text.len()].copy_from_slice(text.as_bytes());
                buf.extend_from_slice(&ids);
            }
        };
        if let Some(codes) = units {
            fmtu(&mut buf, 12, "sDU--");
            fmtu(&mut buf, 40, codes);
        }
        gps_row(&mut buf, 900_000, 50.45, 30.52, 2390);
        buf.extend_from_slice(&[HEAD1, HEAD2, 40]);
        buf.extend_from_slice(&1_000_000u64.to_le_bytes());
        for (lat, lng) in values {
            buf.extend_from_slice(&lat.to_le_bytes());
            buf.extend_from_slice(&lng.to_le_bytes());
        }
        buf
    }

    fn coords_of(bytes: &[u8], name: &str) -> Vec<f64> {
        let formats = parse_formats(bytes);
        let mut out = Vec::new();
        find_record(bytes, &formats, name, |fmt, values| {
            for label in fmt.labels.iter().skip(1) {
                out.push(field_f64(fmt, values, label).unwrap());
            }
            true
        });
        out
    }

    #[test]
    fn share_makes_sea_altitudes_heights_above_home_and_clears_raw_gnss_and_the_serial_parameter() {
        let mut buf = Vec::new();
        push_fmt(&mut buf, 12, "GPS", "QLLe", "TimeUS,Lat,Lng,Alt");
        push_fmt(&mut buf, 14, "POS", "QLLff", "TimeUS,Lat,Lng,Alt,RelHomeAlt");
        push_fmt(&mut buf, 15, "GRXS", "QddB", "TimeUS,prMes,cpMes,sv");
        push_fmt(&mut buf, 16, "PARM", "QNff", "TimeUS,Name,Value,Default");
        push_fmt(&mut buf, 17, "BARO", "Qff", "TimeUS,Alt,AltAMSL");
        let deg = |v: f64| (v * 1e7).round() as i32;
        let head = |buf: &mut Vec<u8>, id: u8| {
            buf.extend_from_slice(&[HEAD1, HEAD2, id]);
            buf.extend_from_slice(&1_000_000u64.to_le_bytes());
        };
        head(&mut buf, 12);
        for v in [deg(50.45), deg(30.52), 18_250] {
            buf.extend_from_slice(&v.to_le_bytes()); // GPS: 182.5 m above sea level
        }
        head(&mut buf, 14);
        buf.extend_from_slice(&deg(50.45).to_le_bytes());
        buf.extend_from_slice(&deg(30.52).to_le_bytes());
        buf.extend_from_slice(&192.5f32.to_le_bytes());
        buf.extend_from_slice(&10.0f32.to_le_bytes());
        head(&mut buf, 15);
        buf.extend_from_slice(&2.1e7f64.to_le_bytes());
        buf.extend_from_slice(&1.1e8f64.to_le_bytes());
        buf.push(7);
        for (name, value) in [("BRD_SERIAL_NUM", 123456.0f32), ("ATC_RAT_RLL_P", 0.135)] {
            head(&mut buf, 16);
            let mut text = [0u8; 16];
            text[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&text);
            buf.extend_from_slice(&value.to_le_bytes());
            buf.extend_from_slice(&0f32.to_le_bytes());
        }
        // A barometer not settled yet: near 0 above sea level, which minus home would give home's altitude away.
        head(&mut buf, 17);
        buf.extend_from_slice(&3.0f32.to_le_bytes());
        buf.extend_from_slice(&0.2f32.to_le_bytes());
        anonymise(&mut buf, &ShareOptions { location: true, board: true, ..Default::default() });
        let formats = parse_formats(&buf);
        let (mut gps, mut pos, mut raw, mut params, mut baro) = (None, None, None, Vec::new(), None);
        let mut incomplete = false;
        walk(&buf, &formats, |fmt, _, values| match fmt.name.as_str() {
            "GPS" => gps = field_f64(fmt, values, "Alt"),
            "POS" => pos = Some((field_f64(fmt, values, "Alt").unwrap(), field_f64(fmt, values, "RelHomeAlt").unwrap())),
            "GRXS" => raw = Some((field_f64(fmt, values, "prMes").unwrap(), field_u64(fmt, values, "sv").unwrap())),
            "PARM" => params.push((field_str(fmt, values, "Name").unwrap(), field_f64(fmt, values, "Value").unwrap())),
            "BARO" => baro = field_f64(fmt, values, "AltAMSL"),
            _ => {}
        }, &mut incomplete);
        assert_eq!(gps, Some(0.0), "home is at height 0");
        let (alt, rel) = pos.unwrap();
        assert!((alt - 10.0).abs() < 1e-3, "10 m above home: {alt}");
        assert_eq!(rel, 10.0, "a height above home stays");
        assert_eq!(raw, Some((0.0, 0)), "raw GNSS keeps only its time");
        assert_eq!(params[0], ("BRD_SERIAL_NUM".to_string(), 0.0));
        assert!((params[1].1 - 0.135).abs() < 1e-6, "other parameters stay");
        assert_eq!(baro, Some(3.0), "the barometer's sea altitude becomes its height above where it was zeroed");
    }

    #[test]
    fn share_moves_every_coordinate_field_the_fmtu_units_name() {
        let east = |lng: f64| (lng - 30.52) * 50.45f64.to_radians().cos();
        let deg = |v: f64| (v * 1e7).round() as i32;
        // Object avoidance: destination and avoidance point, names other than Lat/Lng.
        let mut log = coord_log("OADJ", "QLLLL", "TimeUS,DLat,DLng,OALat,OALng", &[(deg(50.46), deg(30.53)), (deg(50.44), deg(30.51))], Some("sDUDU"));
        anonymise(&mut log, &ShareOptions { location: true, ..Default::default() });
        let got = coords_of(&log, "OADJ");
        let want = [0.01, east(30.53), -0.01, east(30.51)];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-6, "OADJ {got:?} != {want:?}");
        }
        // Replay: the position in an unsigned 'I' field.
        let mut replay = coord_log("RSLL", "QII", "TimeUS,Lat,Lng", &[(deg(50.451), deg(30.521))], Some("sDU"));
        anonymise(&mut replay, &ShareOptions { location: true, ..Default::default() });
        // The parser gives an 'I' field unscaled: degrees * 1e7.
        let got: Vec<f64> = coords_of(&replay, "RSLL").iter().map(|v| v / 1e7).collect();
        assert!((got[0] - 0.001).abs() < 1e-6 && (got[1] - east(30.521)).abs() < 1e-6, "RSLL {got:?}");
        // No FMTU (older firmware): the names decide; a zero (no target) stays zero.
        let mut old = coord_log("NTUN", "QLL", "TimeUS,TLat,TLng", &[(deg(50.452), 0)], None);
        anonymise(&mut old, &ShareOptions { location: true, ..Default::default() });
        let got = coords_of(&old, "NTUN");
        assert!((got[0] - 0.002).abs() < 1e-6, "NTUN {got:?}");
        assert_eq!(got[1], 0.0, "an unset coordinate stays zero");
    }

    /// One row of a test log, each value written in the type its format character names.
    fn push_row(buf: &mut Vec<u8>, type_id: u8, format: &str, values: &[f64]) {
        assert_eq!(format.len(), values.len(), "{format}");
        buf.extend_from_slice(&[HEAD1, HEAD2, type_id]);
        for (c, v) in format.chars().zip(values) {
            match c {
                'Q' => buf.extend_from_slice(&(*v as u64).to_le_bytes()),
                'B' => buf.push(*v as u8),
                'b' => buf.push(*v as i8 as u8),
                'h' => buf.extend_from_slice(&(*v as i16).to_le_bytes()),
                'H' => buf.extend_from_slice(&(*v as u16).to_le_bytes()),
                'I' => buf.extend_from_slice(&(*v as u32).to_le_bytes()),
                'f' => buf.extend_from_slice(&(*v as f32).to_le_bytes()),
                'c' => buf.extend_from_slice(&((*v * 100.0).round() as i16).to_le_bytes()),
                _ => panic!("no writer for format {c}"),
            }
        }
    }

    const EV_FMT: (u8, &str, &str, &str) = (20, "EV", "QB", "TimeUS,Id");

    /// ARM and EV formats; arming at `arm_us`, ArduCopter's NotLanded and LandComplete events at
    /// `takeoff_us` and `land_us` when given, disarming at `disarm_us`.
    fn phase_log(arm_us: u64, takeoff_us: Option<u64>, land_us: Option<u64>, disarm_us: u64) -> (Vec<u8>, Vec<(u64, Vec<u8>)>) {
        let mut head = Vec::new();
        push_fmt(&mut head, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut head, EV_FMT.0, EV_FMT.1, EV_FMT.2, EV_FMT.3);
        let mut rows = Vec::new();
        let mut row = |us: u64, f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = Vec::new();
            f(&mut b);
            rows.push((us, b));
        };
        row(arm_us, &|b| arm_row(b, arm_us, 1));
        if let Some(t) = takeoff_us { row(t, &|b| push_row(b, EV_FMT.0, EV_FMT.2, &[t as f64, 28.0])); }
        if let Some(t) = land_us { row(t, &|b| push_row(b, EV_FMT.0, EV_FMT.2, &[t as f64, 18.0])); }
        row(disarm_us, &|b| arm_row(b, disarm_us, 0));
        (head, rows)
    }

    /// The log of `phase_log` with more rows, all written in time order (a phase row first at a tie).
    fn assemble(head: Vec<u8>, mut rows: Vec<(u64, Vec<u8>)>, more: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
        rows.extend(more);
        rows.sort_by_key(|(us, _)| *us);
        let mut buf = head;
        for (_, b) in rows {
            buf.extend(b);
        }
        buf
    }

    fn row_at(us: u64, type_id: u8, format: &str, values: &[f64]) -> (u64, Vec<u8>) {
        let mut b = Vec::new();
        push_row(&mut b, type_id, format, values);
        (us, b)
    }

    #[test]
    fn audit_reads_vibration_and_clipping_in_flight_only() {
        // Armed at 1 s, airborne from 2 s to 12 s, disarmed at 13 s. VIBE has ArduPilot's format
        // since 4.1: one record per IMU with its running clip counter.
        let (mut head, phases) = phase_log(1_000_000, Some(2_000_000), Some(12_000_000), 13_000_000);
        push_fmt(&mut head, 21, "VIBE", "QBfffI", "TimeUS,IMU,VibeX,VibeY,VibeZ,Clip");
        let mut rows = Vec::new();
        let mut clip = [0.0f64; 2];
        for i in 0..120u64 {
            let us = 1_000_000 + i * 100_000 + 1;
            let flying = (2_000_000..12_000_000).contains(&us);
            // Spool-up on the ground and the landing shake far more than the flight.
            let (v0, v1) = if !flying { (100.0, 100.0) } else if us == 5_000_001 { (90.0, 10.0) } else { (35.0, 10.0) };
            if !flying { clip[0] += 25.0; clip[1] += 25.0; }
            else {
                if i % 30 == 0 { clip[0] += 1.0; }
                clip[1] += 2.0;
            }
            rows.push(row_at(us, 21, "QBfffI", &[us as f64, 0.0, v0, v0 * 0.5, v0 * 0.2, clip[0].floor()]));
            rows.push(row_at(us, 21, "QBfffI", &[us as f64, 1.0, v1, v1, v1, clip[1].floor()]));
        }
        let res = audit_bytes(&assemble(head, phases, rows));
        assert_eq!(res["flight"]["phases"], json!("armed_and_land_detector"), "{}", res["flight"]);
        assert_eq!(res["flight"]["in_air_s"], json!(10.0), "{}", res["flight"]);
        let messages = issue_messages(&res);
        // The 95th percentile in flight is 35; the one 90 m/s² sample is the peak, not the level.
        assert!(messages.iter().any(|m| m.starts_with("IMU 1 vibration 35.0 m/s² in flight") && m.contains("Peak 90.0")), "{messages:?}");
        assert!(messages.iter().all(|m| !m.starts_with("IMU 2 vibration")), "{messages:?}");
        assert_eq!(res["vibrations"]["vibe_x_max"], json!(90.0), "{}", res["vibrations"]);
        // IMU 1 clipped 3 times in flight: info. IMU 2 clipped 198 times: a warning. The clips
        // on the ground before takeoff and after landing do not count.
        assert_eq!(res["vibrations"]["clips_in_flight"], json!([{ "imu": 1, "clips": 3 }, { "imu": 2, "clips": 198 }]), "{}", res["vibrations"]);
        let issues = res["verdict"]["issues"].as_array().unwrap();
        let sev = |part: &str| issues.iter().find(|i| i["message"].as_str().unwrap().contains(part)).map(|i| i["severity"].clone());
        assert_eq!(sev("IMU 1 accelerometer clipped 3 time(s) in flight"), Some(json!("info")), "{messages:?}");
        assert_eq!(sev("IMU 2 accelerometer clipped 198 time(s) in flight"), Some(json!("warning")), "{messages:?}");
        assert_eq!(sev("IMU 1 vibration"), Some(json!("warning")), "{messages:?}");
        // Two warnings; the info costs nothing.
        assert_eq!(res["health"]["score"], json!(80), "{res}");
        assert_eq!(res["health"]["categories"]["vibrations"]["status"], json!("WARN"), "{res}");
    }

    #[test]
    fn a_log_with_nothing_in_flight_is_not_assessed() {
        // Armed on the ground and disarmed again without a takeoff: the land detector never left
        // LandComplete, so the hard spool-up is not a flight.
        let (mut head, phases) = phase_log(1_000_000, None, Some(500_000), 3_000_000);
        push_fmt(&mut head, 21, "VIBE", "QBfffI", "TimeUS,IMU,VibeX,VibeY,VibeZ,Clip");
        let rows = (0..20u64).map(|i| {
            let us = 1_000_000 + i * 100_000 + 1;
            row_at(us, 21, "QBfffI", &[us as f64, 0.0, 80.0, 80.0, 80.0, i as f64 * 50.0])
        }).collect();
        let res = audit_bytes(&assemble(head, phases, rows));
        assert_eq!(res["flight"]["in_air_s"], json!(0.0), "{}", res["flight"]);
        assert_eq!(issue_messages(&res), Vec::<String>::new(), "{res}");
        assert_eq!(res["health"]["score"], Value::Null, "{res}");
        assert_eq!(res["health"]["status"], json!("NOT_ASSESSED"), "{res}");
        assert_eq!(res["verdict"]["safe_to_fly"], Value::Null, "{res}");
        for cat in ["vibrations", "ekf", "power", "gps", "motors", "crash"] {
            assert_eq!(res["health"]["categories"][cat]["status"], json!("NOT_ASSESSED"), "{cat}: {res}");
        }
        assert_eq!(res["vibrations"]["status"], json!("not measured"), "{res}");
    }

    const XKF4: (&str, &str) = ("QBccccHBIb", "TimeUS,C,SV,SP,SH,SM,FS,TS,SS,PI");

    #[test]
    fn audit_reads_ekf_rejections_of_the_primary_core_while_armed() {
        // Armed from 1 s to 20 s, core 0 primary throughout. XKF4 at 10 Hz for both cores.
        let (mut head, phases) = phase_log(1_000_000, None, None, 20_000_000);
        push_fmt(&mut head, 22, "XKF4", XKF4.0, XKF4.1);
        let mut rows = Vec::new();
        for i in 0..200u64 {
            let us = 100_000 + i * 100_000 + 1;
            let t = us as f64 / 1e6;
            // Before arming the primary rejects everything; that is not the flight.
            let sv = if t < 1.0 { 3.0 } else if (2.0..2.3).contains(&t) { 1.5 } else { 0.3 };
            let sm = if (5.0..6.5).contains(&t) { 1.2 } else { 0.2 };
            let ss = if (8.0..8.15).contains(&t) { 1u64 << 14 } else { 1 } as f64;
            let fs = if (9.0..9.05).contains(&t) { 1.0 } else { 0.0 };
            rows.push(row_at(us, 22, XKF4.0, &[us as f64, 0.0, sv, 0.1, 0.1, sm, fs, 0.0, ss, 0.0]));
            // The second core is not the one the vehicle flies on.
            rows.push(row_at(us, 22, XKF4.0, &[us as f64, 1.0, 2.0, 2.0, 2.0, 2.0, 0.0, 0.0, 1.0, 0.0]));
        }
        let res = audit_bytes(&assemble(head, phases, rows));
        let nav = &res["navigation"];
        assert_eq!(res["flight"]["phases"], json!("armed"), "{}", res["flight"]);
        assert_eq!(nav["ekf_source"], json!("XKF4"), "{nav}");
        assert_eq!(nav["ekf_rejected_records"], json!(18), "{nav}");
        assert_eq!(nav["ekf_longest_rejection_s"], json!(1.5), "{nav}");
        assert_eq!(nav["max_ekf_ratio"], json!(1.5), "{nav}");
        let issues = res["verdict"]["issues"].as_array().unwrap();
        let find = |part: &str| issues.iter().find(|i| i["message"].as_str().unwrap().contains(part)).cloned();
        let reject = find("EKF rejected a measurement on its primary core while armed: XKF4 test ratio above 1.0 in 18 record(s), longest 1.5 s from TimeUS 5000001 (peak 1.20)").expect("rejection");
        assert_eq!(reject["severity"], json!("warning"), "{reject}");
        assert_eq!(find("EKF marked the GPS as inaccurate in 2 XKF4 record(s) while armed, first at TimeUS 8000001").expect("glitch")["severity"], json!("warning"));
        assert_eq!(find("attitude or velocity estimate was NaN in 1 XKF4 record(s)").expect("nan")["severity"], json!("critical"));

        // A rejection shorter than the 1 s ArduPilot's EKF check waits is info, and costs nothing.
        let (mut head, phases) = phase_log(1_000_000, None, None, 20_000_000);
        push_fmt(&mut head, 22, "XKF4", XKF4.0, XKF4.1);
        let rows = (0..200u64).map(|i| {
            let us = 100_000 + i * 100_000 + 1;
            let sv = if (2.0..2.3).contains(&(us as f64 / 1e6)) { 1.5 } else { 0.3 };
            row_at(us, 22, XKF4.0, &[us as f64, 0.0, sv, 0.1, 0.1, 0.1, 0.0, 0.0, 1.0, 0.0])
        }).collect();
        let res = audit_bytes(&assemble(head, phases, rows));
        let issues = res["verdict"]["issues"].as_array().unwrap();
        assert_eq!(issues.len(), 1, "{res}");
        assert_eq!(issues[0]["severity"], json!("info"), "{res}");
        assert!(issues[0]["message"].as_str().unwrap().contains("longest 0.3 s"), "{res}");
        assert_eq!(res["health"]["categories"]["ekf"]["status"], json!("PASS"), "{res}");
        assert_eq!(res["health"]["score"], json!(100), "{res}");
    }

    const BAT: (&str, &str) = ("QBfffffcfBBB", "TimeUS,Inst,Volt,VoltR,Curr,CurrTot,EnrgTot,Temp,Res,RemPct,H,SH");

    /// One PARM row; its format is type 24, "QNf".
    fn param_at(us: u64, name: &str, value: f32) -> (u64, Vec<u8>) {
        let mut b = vec![HEAD1, HEAD2, 24];
        b.extend_from_slice(&us.to_le_bytes());
        let mut bytes = [0u8; 16];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        b.extend_from_slice(&bytes);
        b.extend_from_slice(&value.to_le_bytes());
        (us, b)
    }

    /// PARM rows at the start of a log.
    fn push_params(head: &mut Vec<u8>, params: &[(&str, f32)]) {
        push_fmt(head, 24, "PARM", "QNf", "TimeUS,Name,Value");
        for (name, value) in params {
            head.extend(param_at(0, name, *value).1);
        }
    }

    /// One MSG row; its format is type 26, "QZ".
    fn msg_at(us: u64, text: &str) -> (u64, Vec<u8>) {
        let mut b = vec![HEAD1, HEAD2, 26];
        b.extend_from_slice(&us.to_le_bytes());
        let mut bytes = [0u8; 64];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        b.extend_from_slice(&bytes);
        (us, b)
    }

    fn err_at(us: u64, subsystem: u8, code: u8) -> (u64, Vec<u8>) {
        let mut b = Vec::new();
        err_row(&mut b, us, subsystem, code);
        (us, b)
    }

    fn event_at(us: u64, id: f64) -> (u64, Vec<u8>) {
        row_at(us, EV_FMT.0, EV_FMT.2, &[us as f64, id])
    }

    /// Airborne from 2 s to 12 s, disarmed at 13 s, with the formats of MSG and ERR.
    fn short_flight(params: &[(&str, f32)]) -> (Vec<u8>, Vec<(u64, Vec<u8>)>) {
        let (mut head, phases) = phase_log(1_000_000, Some(2_000_000), Some(12_000_000), 13_000_000);
        push_fmt(&mut head, 26, "MSG", "QZ", "TimeUS,Message");
        push_fmt(&mut head, 11, "ERR", "QBB", "TimeUS,Subsys,ECode");
        push_params(&mut head, params);
        (head, phases)
    }

    #[test]
    fn audit_counts_an_ekf_lane_switch_once_and_only_in_flight() {
        let (mut head, phases) = short_flight(&[]);
        push_fmt(&mut head, 22, "XKF4", XKF4.0, XKF4.1);
        let mut rows = Vec::new();
        for i in 0..150u64 {
            let us = i * 100_000 + 1;
            let t = us as f64 / 1e6;
            let core = if (6.0..12.5).contains(&t) { 1.0 } else { 0.0 };
            // The compass ratio of core 0 is over 1 just before the switch; the velocity ratio peaks long after it.
            let sm = if (5.0..6.0).contains(&t) { 1.4 } else { 0.2 };
            let sv = if (10.0..10.2).contains(&t) { 3.0 } else { 0.3 };
            for c in [0.0, 1.0] {
                rows.push(row_at(us, 22, XKF4.0, &[us as f64, c, sv, 0.1, 0.1, sm, 0.0, 0.0, 1.0, core]));
            }
        }
        // ArduPilot writes one switch three times, and the yaw reset that comes with it.
        rows.extend([msg_at(6_000_000, "EKF3 lane switch 1"), err_at(6_000_010, 24, 1), msg_at(6_000_020, "EKF3 primary changed:1"), event_at(6_000_030, 62.0)]);
        // Back to core 0 after the landing; an EKF check that ended, and one that failed on the ground.
        rows.extend([err_at(8_000_000, 16, 0), err_at(8_000_000, 17, 0), msg_at(12_500_000, "EKF3 lane switch 0"), err_at(12_500_010, 24, 0)]);
        rows.extend([err_at(14_000_000, 16, 2), err_at(14_000_000, 17, 1)]);
        let res = audit_bytes(&assemble(head, phases, rows));
        let nav = &res["navigation"];
        assert_eq!(nav["ekf_lane_switches"], json!([{ "time_us": 6_000_000, "new_core": 1 }]), "{nav}");
        assert_eq!((&nav["ekf_errors"], &nav["ekf_failsafes"]), (&json!(0), &json!(0)), "{nav}");
        let messages = issue_messages(&res);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(messages[0], "EKF switched its primary core 1 time(s) in flight, first at TimeUS 6000000. In the 2 s before a switch: compass test ratio 1.4.");
    }

    #[test]
    fn audit_names_the_cause_of_a_yaw_reset() {
        let of = |us: u64, text: Option<&str>| {
            let (head, phases) = short_flight(&[]);
            let mut rows = vec![event_at(us, 62.0)];
            rows.extend(text.map(|text| msg_at(us, text)));
            issue_messages(&audit_bytes(&assemble(head, phases, rows)))
        };
        let ground = of(5_000_000, Some("EKF3 IMU0 ground mag anomaly, yaw re-aligned"));
        assert!(ground.len() == 1 && ground[0].contains("near the ground the magnetic field was distorted"), "{ground:?}");
        let emergency = of(5_000_000, Some("EKF3 IMU0 emergency yaw reset"));
        assert!(emergency.len() == 1 && emergency[0].starts_with("EKF made 1 emergency yaw reset(s) in flight, first at TimeUS 5000000"), "{emergency:?}");
        let bare = of(5_000_000, None);
        assert!(bare.len() == 1 && bare[0].contains("no message that says why"), "{bare:?}");
        // The first alignment is no fault, and neither is a reset on the ground.
        for aligned in ["EKF3 IMU0 MAG0 in-flight yaw alignment complete", "EKF3 IMU0 yaw aligned using GPS"] {
            assert_eq!(of(5_000_000, Some(aligned)), Vec::<String>::new());
        }
        assert_eq!(of(1_500_000, None), Vec::<String>::new());
    }

    #[test]
    fn audit_reads_which_failsafes_and_checks_can_act() {
        let of = |params: &[(&str, f32)]| {
            let (head, phases) = short_flight(params);
            issue_messages(&audit_bytes(&assemble(head, phases, Vec::new())))
        };
        assert_eq!(of(&[("ARMING_CHECK", 0.0)]), ["Arming checks are completely disabled (ARMING_CHECK = 0)."]);
        assert_eq!(of(&[("ARMING_SKIPCHK", -1.0)]), ["Arming checks are completely disabled (ARMING_SKIPCHK = -1)."]);
        assert_eq!(of(&[("ARMING_SKIPCHK", 0.0), ("FS_THR_ENABLE", 1.0)]), Vec::<String>::new());
        assert_eq!(of(&[("FS_THR_ENABLE", 0.0)]), ["The radio failsafe is off (FS_THR_ENABLE = 0)."]);
        assert_eq!(of(&[("THR_FAILSAFE", 2.0)]), ["The radio failsafe is off (THR_FAILSAFE = 2)."]);
        let battery = |low: (f32, f32), critical: (f32, f32)| of(&[
            ("BATT_MONITOR", 4.0), ("BATT_FS_LOW_ACT", low.0), ("BATT_LOW_VOLT", low.1), ("BATT_LOW_MAH", 0.0),
            ("BATT_FS_CRT_ACT", critical.0), ("BATT_CRT_VOLT", critical.1), ("BATT_CRT_MAH", 0.0),
        ]);
        assert!(battery((0.0, 10.5), (0.0, 0.0))[0].starts_with("The battery failsafe takes no action"));
        assert!(battery((2.0, 0.0), (1.0, 0.0))[0].contains("so it never triggers"));
        // One stage that acts is a failsafe.
        assert_eq!(battery((0.0, 10.5), (1.0, 19.0)), Vec::<String>::new());
        assert_eq!(battery((2.0, 10.5), (0.0, 0.0)), Vec::<String>::new());
        // No battery monitor, no battery failsafe to miss.
        assert_eq!(of(&[("BATT_MONITOR", 0.0), ("BATT_FS_LOW_ACT", 0.0)]), Vec::<String>::new());
    }

    #[test]
    fn audit_judges_the_motor_outputs_only() {
        const RCOU: (&str, &str) = ("QHHHHHHHH", "TimeUS,C1,C2,C3,C4,C5,C6,C7,C8");
        let motors: Vec<(&str, f32)> = vec![("SERVO1_FUNCTION", 33.0), ("SERVO2_FUNCTION", 34.0), ("SERVO3_FUNCTION", 35.0), ("SERVO4_FUNCTION", 36.0), ("SERVO8_FUNCTION", 2.0)];
        let of = |params: &[(&str, f32)], motor: f64, servo: f64| {
            let (mut head, phases) = short_flight(params);
            push_fmt(&mut head, 27, "RCOU", RCOU.0, RCOU.1);
            let rows = (0..120u64).map(|i| {
                let us = 1_000_001 + i * 100_000;
                row_at(us, 27, RCOU.0, &[us as f64, motor, motor, motor, motor, 0.0, 0.0, 0.0, servo])
            }).collect();
            audit_bytes(&assemble(head, phases, rows))
        };
        // A flap at its end stop is not a motor without margin.
        let res = of(&motors, 1450.0, 2000.0);
        assert_eq!(res["motors"]["saturation_count"], json!(0), "{}", res["motors"]);
        assert_eq!(issue_messages(&res), Vec::<String>::new());
        // Full thrust is MOT_SPIN_MAX 0.95 of the PWM range: 1950 of 1000..2000.
        assert_eq!(of(&motors, 1950.0, 1500.0)["motors"]["saturation_count"], json!(400));
        assert_eq!(of(&motors, 1949.0, 1500.0)["motors"]["saturation_count"], json!(400));
        assert_eq!(of(&motors, 1948.0, 1500.0)["motors"]["saturation_count"], json!(0));
        let mut narrow = motors.clone();
        narrow.extend([("MOT_PWM_MIN", 1100.0), ("MOT_PWM_MAX", 1900.0), ("MOT_SPIN_MAX", 0.9)]);
        assert_eq!(of(&narrow, 1820.0, 1500.0)["motors"]["saturation_count"], json!(400));
        // Without the functions of the outputs every one of them counts, as before.
        assert!(of(&[], 1450.0, 2000.0)["motors"]["saturation_count"].as_u64().unwrap() > 0);
        // A log that opens in flight writes outputs before its parameters: they still say which are motors.
        let (mut head, phases) = short_flight(&[]);
        push_fmt(&mut head, 27, "RCOU", RCOU.0, RCOU.1);
        let mut rows: Vec<(u64, Vec<u8>)> = (0..100u64).map(|i| {
            let us = 2_000_001 + i * 100_000;
            row_at(us, 27, RCOU.0, &[us as f64, 1450.0, 1450.0, 1450.0, 1450.0, 0.0, 0.0, 0.0, 2000.0])
        }).collect();
        rows.extend(motors.iter().map(|(name, value)| param_at(9_000_000, name, *value)));
        assert_eq!(audit_bytes(&assemble(head, phases, rows))["motors"]["saturation_count"], json!(0));
        // A fixed wing has no multirotor motor to judge.
        let plane = of(&[("SERVO1_FUNCTION", 4.0), ("SERVO3_FUNCTION", 70.0)], 2000.0, 2000.0);
        assert_eq!(plane["health"]["categories"]["motors"]["status"], json!("NOT_ASSESSED"), "{plane}");
        assert_eq!(issue_messages(&plane), Vec::<String>::new());
    }

    #[test]
    fn audit_calls_control_lost_where_arducopter_does() {
        const ATT: (&str, &str) = ("Qffff", "TimeUS,DesRoll,Roll,DesPitch,Pitch");
        let of = |firmware: &str, mode: f64, desired: f64, actual: f64, from: u64| {
            let (mut head, phases) = short_flight(&[]);
            push_fmt(&mut head, 28, "ATT", ATT.0, ATT.1);
            push_fmt(&mut head, 29, "MODE", "QBBB", "TimeUS,Mode,ModeNum,Rsn");
            let mut rows = vec![msg_at(1, firmware), row_at(2, 29, "QBBB", &[2.0, mode, mode, 1.0])];
            rows.extend((0..60u64).map(|i| {
                let us = from + i * 50_000;
                let off = i < 40;
                row_at(us, 28, ATT.0, &[us as f64, if off { desired } else { 0.0 }, if off { actual } else { 0.0 }, 0.0, 0.0])
            }));
            issue_messages(&audit_bytes(&assemble(head, phases, rows))).iter().filter(|m| m.starts_with("Attitude control")).count()
        };
        let copter = "ArduCopter V4.6.0 (01234567)";
        assert_eq!(of(copter, 5.0, 0.0, 60.0, 5_000_001), 1);
        // The same error for a plane is the roll demand of its navigation, and in ACRO or FLIP it is flown on purpose.
        assert_eq!(of("ArduPlane V4.6.0 (01234567)", 5.0, 60.0, 0.0, 5_000_001), 0);
        assert_eq!(of(copter, 1.0, 0.0, 60.0, 5_000_001), 0);
        assert_eq!(of(copter, 14.0, 0.0, 60.0, 5_000_001), 0);
        // 179° and -179° are 2° apart, and a vehicle tipped by hand after landing is not in flight.
        assert_eq!(of(copter, 5.0, 179.0, -179.0, 5_000_001), 0);
        assert_eq!(of(copter, 5.0, 0.0, 60.0, 12_000_001), 0);
    }

    const ATT_YAW: (&str, &str) = ("Qffffff", "TimeUS,DesRoll,Roll,DesPitch,Pitch,DesYaw,Yaw");

    /// One ATT record a tenth of a second from `from` to `to` (seconds), with the given roll error.
    fn att_rows(from: f64, to: f64, roll: f64) -> Vec<(u64, Vec<u8>)> {
        ((from * 10.0) as u64..(to * 10.0) as u64).map(|i| {
            let us = i * 100_000 + 1;
            row_at(us, 28, ATT_YAW.0, &[us as f64, 0.0, roll, 0.0, 0.0, 90.0, 90.0])
        }).collect()
    }

    /// (severity, sentence id) of each issue.
    fn issue_ids(res: &Value) -> Vec<(String, String)> {
        res["verdict"]["issues"].as_array().unwrap().iter().map(|i| (i["severity"].as_str().unwrap().to_string(), i["say"]["id"].as_str().unwrap().to_string())).collect()
    }

    fn ids(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(severity, id)| (severity.to_string(), id.to_string())).collect()
    }

    #[test]
    fn thrust_error_is_one_angle_and_not_two() {
        let of = |des: [f64; 3], act: [f64; 3]| {
            let mut head = Vec::new();
            push_fmt(&mut head, 28, "ATT", ATT_YAW.0, ATT_YAW.1);
            let log = assemble(head, Vec::new(), vec![row_at(1, 28, ATT_YAW.0, &[1.0, des[0], act[0], des[1], act[1], des[2], act[2]])]);
            let formats = parse_formats(&log);
            let mut out = None;
            walk_only(&log, &formats, &["ATT"], |fmt, _, values| out = thrust_error_deg(fmt, values), &mut false);
            out.unwrap()
        };
        assert!((of([0.0; 3], [30.0, 0.0, 0.0]) - 30.0).abs() < 1e-3);
        // 179° and -179° are 2° apart.
        assert!((of([179.0, 0.0, 0.0], [-179.0, 0.0, 0.0]) - 2.0).abs() < 1e-3);
        // Straight up, roll and yaw are the same turn: the angles differ by 90° and the thrust points the same way.
        assert!(of([0.0, 90.0, 0.0], [90.0, 90.0, 90.0]) < 1e-3);
        // The same lean toward another heading is another direction, and a heading alone is none.
        assert!((of([0.0, 45.0, 0.0], [0.0, 45.0, 180.0]) - 90.0).abs() < 1e-3);
        assert!(of([0.0; 3], [0.0, 0.0, 170.0]) < 1e-3);
    }

    #[test]
    fn audit_tells_a_loss_of_control_the_vehicle_flew_on_from() {
        let of = |rows: Vec<Vec<(u64, Vec<u8>)>>| {
            let (mut head, phases) = short_flight(&[]);
            push_fmt(&mut head, 28, "ATT", ATT_YAW.0, ATT_YAW.1);
            push_fmt(&mut head, 23, "VIBE", "QBfffI", "TimeUS,IMU,VibeX,VibeY,VibeZ,Clip");
            push_fmt(&mut head, 21, "CTUN", "Qf", "TimeUS,Alt");
            let mut all = vec![msg_at(1, "ArduCopter V4.6.0 (01234567)")];
            all.extend(rows.into_iter().flatten());
            audit_bytes(&assemble(head, phases, all))
        };
        let vibe = |from: f64, to: f64, level: f64| -> Vec<(u64, Vec<u8>)> {
            ((from * 10.0) as u64..(to * 10.0) as u64).map(|i| {
                let us = i * 100_000 + 2;
                row_at(us, 23, "QBfffI", &[us as f64, 0.0, level, 1.0, 1.0, 0.0])
            }).collect()
        };
        // The height over the ground from 6 s on; 30 m before.
        let heights = |after: f64| -> Vec<(u64, Vec<u8>)> {
            (0..120u64).map(|i| {
                let us = i * 100_000 + 3;
                row_at(us, 21, "Qf", &[us as f64, if us < 2_000_000 { 0.0 } else if us < 6_000_000 { 30.0 } else { after }])
            }).collect()
        };
        // Off its target from 4 s to 6 s, then six seconds of flight.
        let turned = || vec![att_rows(2.0, 4.0, 1.0), att_rows(4.0, 6.0, 70.0), att_rows(6.0, 12.0, 1.0)];
        let back = of([turned(), vec![heights(12.0)]].concat());
        // Level on the ground with the motors on is no flight, and without a height nothing shows that it flew on.
        for down in [of([turned(), vec![heights(0.4)]].concat()), of(turned())] {
            assert_eq!(issue_ids(&down), ids(&[("critical", "audit.control_lost")]));
        }
        assert_eq!(issue_ids(&back), ids(&[("warning", "audit.control_regained")]));
        assert_eq!(back["health"]["categories"]["crash"]["status"], json!("PASS"), "{back}");
        // The shaking of the fall is the result of the loss, and that of the flight before it is not.
        let fall = of(vec![att_rows(2.0, 9.0, 1.0), att_rows(9.0, 12.0, 70.0), vibe(2.0, 9.0, 10.0), vibe(9.0, 12.0, 200.0)]);
        assert_eq!(issue_ids(&fall), ids(&[("critical", "audit.control_lost")]));
        assert_eq!(fall["health"]["status"], json!("FAIL"));
        let shaken = of(vec![att_rows(2.0, 9.0, 1.0), att_rows(9.0, 12.0, 70.0), vibe(2.0, 9.0, 80.0)]);
        assert_eq!(issue_ids(&shaken), ids(&[("critical", "audit.control_lost"), ("critical", "audit.vibration")]));
        // A crash the firmware declared is one, however the attitude looks after it.
        let crash = of(vec![att_rows(2.0, 5.0, 1.0), att_rows(5.0, 8.0, 70.0), vec![err_at(8_000_000, 12, 1)], att_rows(8.1, 12.0, 1.0)]);
        assert_eq!(issue_ids(&crash), ids(&[("critical", "audit.crash"), ("critical", "audit.control_lost")]));
        // Less than a second off the target is no loss.
        assert_eq!(issue_ids(&of(vec![att_rows(4.0, 4.8, 70.0), att_rows(4.8, 12.0, 1.0)])), ids(&[]));
    }

    #[test]
    fn audit_judges_the_next_flight_after_a_loss_of_control() {
        let records = [
            (1, ControlRecord::Armed(true)), (2_000_000, ControlRecord::Error(80.0)), (4_000_000, ControlRecord::Error(80.0)),
            (5_000_000, ControlRecord::Armed(false)), (9_000_000, ControlRecord::Armed(true)), (10_000_000, ControlRecord::Error(1.0)),
        ];
        let control = control_of(&records, true, false, false, |armed, _| armed);
        assert_eq!(control.aftermath, [(2_000_000, 9_000_000)]);
        assert!(control.after_loss(6_000_000) && !control.after_loss(9_500_000) && !control.after_loss(1_000_000));
        assert!(!control.worst().unwrap().recovered);
        // The desired attitude of a plane is no target it must hold.
        let plane = control_of(&records, false, false, false, |armed, _| armed);
        assert!(plane.worst().is_none() && plane.aftermath.is_empty());
        assert_eq!(plane.armed_samples, 3);
    }

    #[test]
    fn audit_reports_what_the_firmware_reported() {
        let of = |rows: Vec<(u64, Vec<u8>)>| {
            let (mut head, phases) = short_flight(&[]);
            push_fmt(&mut head, 29, "MODE", "QBBB", "TimeUS,Mode,ModeNum,Rsn");
            audit_bytes(&assemble(head, phases, rows))
        };
        let mode = |us: u64, mode: f64, reason: f64| row_at(us, 29, "QBBB", &[us as f64, mode, mode, reason]);
        // The same failsafe in ERR and in the mode change that follows is one, and its end is none.
        let battery = of(vec![err_at(5_000_000, 6, 1), mode(5_000_010, 6.0, 4.0), err_at(7_000_000, 6, 0)]);
        assert_eq!(issue_messages(&battery), ["The battery failsafe triggered 1 time(s) in flight, first at TimeUS 5000000."]);
        // ArduPlane writes the mode change only.
        assert_eq!(issue_ids(&of(vec![mode(5_000_000, 11.0, 3.0)])), ids(&[("warning", "audit.fs_radio")]));
        // A radio switched off after the landing is no fault of the flight; an internal error is one at any time.
        assert_eq!(issue_ids(&of(vec![err_at(12_500_000, 5, 1), err_at(500_000, 30, 1)])), ids(&[("warning", "audit.internal_error")]));
        assert_eq!(issue_ids(&of(vec![err_at(6_000_000, 19, 1)])), ids(&[("critical", "audit.cpu_failsafe")]));
        let thrust = of(vec![err_at(4_000_000, 25, 1), msg_at(4_000_001, "Potential Thrust Loss (3)"), err_at(8_000_000, 25, 1), msg_at(8_000_001, "Potential Thrust Loss (3)")]);
        assert_eq!(issue_ids(&thrust), ids(&[("warning", "audit.thrust_loss_motor")]));
        assert!(issue_messages(&thrust)[0].contains("2 time(s)") && issue_messages(&thrust)[0].ends_with("The motor it drove hardest: M3 ×2."), "{thrust}");
    }

    #[test]
    fn a_rover_reports_its_failsafes_in_texts_and_mode_changes() {
        let log = |rows: Vec<(u64, Vec<u8>)>| {
            let (mut head, phases) = short_flight(&[("ATC_STR_RAT_P", 0.2)]);
            push_fmt(&mut head, 29, "MODE", "QBBB", "TimeUS,Mode,ModeNum,Rsn");
            assemble(head, phases, [vec![msg_at(100, "ArduRover V4.7.3 (d9c5097c)")], rows].concat())
        };
        let mode = |us: u64, mode: f64, reason: f64| row_at(us, 29, "QBBB", &[us as f64, mode, mode, reason]);
        let flags = |log: &[u8]| -> Vec<(String, String)> {
            scan_bytes(log).0["flags"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap().to_string(), f["text"].as_str().unwrap().to_string())).collect()
        };
        // The radio and the ground station share one reason of the mode change (25), and there is no ERR.
        let radio = log(vec![msg_at(5_000_000, "Radio Failsafe"), mode(5_000_010, 4.0, 25.0), msg_at(7_000_000, "Radio Failsafe Cleared")]);
        assert_eq!(issue_messages(&audit_bytes(&radio)), ["The radio failsafe triggered 1 time(s) in flight, first at TimeUS 5000000: the RC signal was lost."]);
        assert_eq!(flags(&radio), ids(&[("fs", "Radio failsafe")]));
        let station = log(vec![msg_at(5_000_000, "GCS Failsafe"), mode(5_000_010, 11.0, 25.0)]);
        assert_eq!(issue_ids(&audit_bytes(&station)), ids(&[("warning", "audit.fs_gcs")]));
        assert_eq!(flags(&station), ids(&[("fs", "GCS failsafe")]));
        let battery = log(vec![mode(5_000_000, 4.0, 4.0)]);
        assert_eq!(issue_ids(&audit_bytes(&battery)), ids(&[("warning", "audit.fs_battery")]));
        assert_eq!(flags(&battery), ids(&[("batt", "Battery failsafe")]));

        // Without a position MANUAL goes on, and AUTO ends in FS_EKF_ACTION.
        let ekf = |number: f64| log(vec![mode(3_000_000, number, 2.0), err_at(5_000_000, 16, 2), err_at(5_000_001, 17, 1), err_at(6_000_000, 16, 0), err_at(6_000_001, 17, 0)]);
        for number in [0.0, 1.0, 3.0, 4.0] {
            let res = audit_bytes(&ekf(number));
            assert_eq!(issue_ids(&res), ids(&[("info", "audit.ekf_unneeded")]), "mode {number}: {res}");
            assert_eq!(res["health"]["categories"]["ekf"]["status"], json!("PASS"), "{res}");
            assert!(flags(&ekf(number)).is_empty());
        }
        assert_eq!(issue_ids(&audit_bytes(&ekf(10.0))), ids(&[("critical", "audit.ekf_failsafe")]));
        assert_eq!(flags(&ekf(10.0)).len(), 2);
    }

    #[test]
    fn a_rovers_loop_is_read_only_while_it_runs() {
        let row = |i: u64, value: f64| (i * 20_000, value, value * 0.9);
        let moving: Vec<_> = (0..50).map(|i| row(i, 1.0 + i as f64 * 0.01)).collect();
        let standing: Vec<_> = (50..150).map(|i| row(i, 1.49)).collect();
        let again: Vec<_> = (150..200).map(|i| row(i, i as f64 * 0.01)).collect();
        let (live, idle_s) = pid_live_records([moving.clone(), standing, again.clone()].concat());
        // The last value of the loop stays; its repeats do not.
        assert_eq!(live.len(), 100);
        assert_eq!(live.last(), again.last());
        assert!((idle_s - 2.0).abs() < 0.03, "{idle_s}");
        // A target held still is not a loop that stopped: the measured value moves.
        let held: Vec<_> = (0..100u64).map(|i| (i * 20_000, 1.0, 1.0 + (i % 7) as f64 * 1e-3)).collect();
        assert_eq!(pid_live_records(held.clone()), (held, 0.0));
    }

    #[test]
    fn audit_says_why_the_vehicle_did_not_arm() {
        let of = |texts: &[(u64, &str)]| {
            let mut head = Vec::new();
            push_fmt(&mut head, 26, "MSG", "QZ", "TimeUS,Message");
            audit_bytes(&assemble(head, Vec::new(), texts.iter().map(|(us, text)| msg_at(*us, text)).collect()))
        };
        // The GPS had its fix long before the end: only the last reasons are told, each once.
        let refused = of(&[(5_000_000, "PreArm: GPS 1: Bad fix"), (60_000_000, "PreArm: Compass not calibrated"), (90_000_000, "PreArm: Compass not calibrated"), (95_000_000, "Arm: Throttle too high")]);
        assert_eq!(issue_messages(&refused), ["The vehicle did not arm in this log. The last reasons: Compass not calibrated, Throttle too high."]);
        assert_eq!(issue_ids(&refused), ids(&[("warning", "audit.arm_refused")]));
        assert_eq!(issue_ids(&of(&[(5_000_000, "PreArm: Compass not calibrated")])), ids(&[("info", "audit.arm_refused")]));
        // A vehicle that armed later had its reasons met.
        let (head, phases) = short_flight(&[]);
        assert_eq!(issue_ids(&audit_bytes(&assemble(head, phases, vec![msg_at(500_000, "PreArm: Compass not calibrated")]))), ids(&[]));
        let dump = of(&[(5_000_000, "CrashDump data detected")]);
        assert_eq!(issue_ids(&dump), ids(&[("warning", "audit.crash_dump")]));
    }

    #[test]
    fn audit_names_a_log_that_ends_in_the_air() {
        let of = |last_alt: f64, land: Option<u64>| {
            let mut head = Vec::new();
            push_fmt(&mut head, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
            push_fmt(&mut head, EV_FMT.0, EV_FMT.1, EV_FMT.2, EV_FMT.3);
            push_fmt(&mut head, 21, "CTUN", "Qf", "TimeUS,Alt");
            let mut arm = Vec::new();
            arm_row(&mut arm, 1_000_000, 1);
            let mut rows = vec![(1_000_000, arm), event_at(2_000_000, 28.0)];
            rows.extend(land.map(|us| event_at(us, 18.0)));
            rows.extend((0..100u64).map(|i| {
                let us = i * 100_000 + 1;
                row_at(us, 21, "Qf", &[us as f64, if us < 2_000_000 { 100.0 } else { 100.0 + last_alt }])
            }));
            issue_messages(&audit_bytes(&assemble(head, Vec::new(), rows)))
        };
        assert_eq!(of(20.0, None), ["The log ends at TimeUS 9900001 in the air, 20 m above the takeoff point, with no landing and no disarm."]);
        // Props spun on a bench, and a landing on a roof with the battery pulled before the disarm.
        assert_eq!(of(0.3, None), Vec::<String>::new());
        assert_eq!(of(20.0, Some(9_000_000)), Vec::<String>::new());
    }

    #[test]
    fn audit_names_a_bug_of_the_release_only_where_it_can_act() {
        let of = |firmware: &str, text: &str, params: &[(&str, f32)]| {
            let (head, phases) = short_flight(params);
            issue_messages(&audit_bytes(&assemble(head, phases, vec![msg_at(1, firmware), msg_at(2, text)])))
        };
        let crsf = "RC Protocol: CRSF";
        assert_eq!(of("ArduCopter V4.5.0 (01234567)", crsf, &[]), ["A damaged CRSF frame (Crossfire, ELRS) can stop the autopilot in firmware 4.5.0. Release 4.5.1 fixes it."]);
        assert_eq!(of("ArduPlane V4.2.1 (01234567)", "RCInput: decoding CRSF", &[]).len(), 1);
        assert_eq!(of("ArduCopter V4.5.0 (01234567)", "RC Protocol: SBUS", &[]), Vec::<String>::new());
        assert_eq!(of("ArduCopter V4.5.1 (01234567)", crsf, &[]), Vec::<String>::new());
        assert_eq!(of("ArduCopter V4.5.0-dev (01234567)", crsf, &[]), Vec::<String>::new());
        assert!(of("ArduCopter V4.3.5 (01234567)", "RC Protocol: SBUS", &[("SERVO_BLH_BDMASK", 15.0)])[0].contains("71.6 minutes"));
        assert_eq!(of("ArduCopter V4.3.5 (01234567)", "RC Protocol: SBUS", &[("SERVO_BLH_BDMASK", 0.0)]), Vec::<String>::new());
        // The release that fixed it is one patch earlier on ArduPlane.
        assert_eq!(of("ArduPlane V4.3.5 (01234567)", "RC Protocol: SBUS", &[("SERVO_BLH_BDMASK", 15.0)]), Vec::<String>::new());
    }

    #[test]
    fn audit_does_not_judge_a_battery_by_a_capacity_it_overdrew() {
        let of = |used: f64| {
            let (mut head, phases) = short_flight(&[("BATT_CAPACITY", 3300.0)]);
            push_fmt(&mut head, 20, "BAT", "QBffff", "TimeUS,Inst,Volt,VoltR,Curr,CurrTot");
            let rows = (20..120u64).map(|i| {
                let us = i * 100_000 + 1;
                row_at(us, 20, "QBffff", &[us as f64, 0.0, 22.0, 22.3, 150.0, used])
            }).collect();
            audit_bytes(&assemble(head, phases, rows))
        };
        assert_eq!(issue_ids(&of(3000.0)), ids(&[("warning", "audit.c_rate")]));
        let wrong = of(8000.0);
        assert_eq!(issue_messages(&wrong), ["Battery 1 gave 8000 mAh, but BATT_CAPACITY is 3300 mAh: the parameter or the current sensor is wrong."]);
        assert!(wrong["power"]["batteries"][0]["peak_c_rate"].is_null(), "{wrong}");
    }

    #[test]
    fn audit_reads_the_gps_in_use_and_only_when_the_ekf_flies_on_it() {
        const GPS: (&str, &str) = ("QBBBfB", "TimeUS,I,Status,NSats,HDop,U");
        let of = |params: &[(&str, f32)], lost_unit: f64| {
            let (mut head, phases) = short_flight(params);
            push_fmt(&mut head, 25, "GPS", GPS.0, GPS.1);
            let mut rows = Vec::new();
            for i in 0..150u64 {
                let us = i * 100_000 + 1;
                for unit in [0.0, 1.0] {
                    let lost = unit == lost_unit && (6_000_000..8_000_000).contains(&us);
                    let (fix, sats) = if lost { (1.0, 3.0) } else { (3.0, 14.0) };
                    rows.push(row_at(us, 25, GPS.0, &[us as f64, unit, fix, sats, 0.8, if unit == 0.0 { 1.0 } else { 0.0 }]));
                }
            }
            issue_messages(&audit_bytes(&assemble(head, phases, rows)))
        };
        assert_eq!(of(&[], 0.0), ["GPS had no 3D fix in flight: at its worst fix type 1 with 3 satellites, at TimeUS 6000001."]);
        assert_eq!(of(&[], 1.0), Vec::<String>::new());
        // Optical flow or an external position in every source set: the GPS is not what the vehicle flies on.
        assert_eq!(of(&[("EK3_SRC1_POSXY", 0.0), ("EK3_SRC1_VELXY", 5.0)], 0.0), Vec::<String>::new());
        assert_eq!(of(&[("EK3_SRC1_POSXY", 6.0), ("EK3_SRC1_VELXY", 6.0), ("EK3_SRC2_POSXY", 3.0)], 0.0).len(), 1);
    }

    /// Gyro batches at 1 kHz, each one line of `hz` with its amplitude (rad/s) at its time.
    fn batches_at(batches: &[(u64, f64, f64)]) -> Vec<(u64, Vec<u8>)> {
        let mut rows = Vec::new();
        for (n, (us, hz, amp)) in batches.iter().enumerate() {
            let mut b = Vec::new();
            push_row(&mut b, 248, "QHBBHHQf", &[*us as f64, n as f64, 1.0, 0.0, 100.0, 256.0, *us as f64, 1000.0]);
            for seq in 0..8u16 {
                b.extend_from_slice(&[HEAD1, HEAD2, 249]);
                b.extend_from_slice(&us.to_le_bytes());
                b.extend_from_slice(&(n as u16).to_le_bytes());
                b.extend_from_slice(&seq.to_le_bytes());
                for axis in 0..3 {
                    for k in 0..32u16 {
                        let t = (seq as f64 * 32.0 + k as f64) / 1000.0;
                        let sample = if axis == 0 { amp * (2.0 * std::f64::consts::PI * hz * t).sin() } else { 0.0 };
                        b.extend_from_slice(&((sample * 100.0).round() as i16).to_le_bytes());
                    }
                }
            }
            rows.push((*us, b));
        }
        rows
    }

    fn batch_flight(params: &[(&str, f32)], batches: &[(u64, f64, f64)]) -> Vec<u8> {
        let (mut head, phases) = short_flight(params);
        push_fmt(&mut head, 248, "ISBH", "QHBBHHQf", "TimeUS,N,type,instance,mul,smp_cnt,SampleUS,smp_rate");
        push_fmt(&mut head, 249, "ISBD", "QHHaaa", "TimeUS,N,seqno,x,y,z");
        assemble(head, phases, batches_at(batches))
    }

    #[test]
    fn filter_review_reads_the_gyro_in_flight_and_inside_the_interval() {
        // Motors that idle on the ground at 40 Hz and shake harder than the flight at 100 Hz, then at 150 Hz.
        let ground = [(1_200_000, 40.0, 20.0), (1_500_000, 40.0, 20.0), (12_500_000, 40.0, 20.0)];
        let air = [(4_000_000, 100.0, 2.0), (5_000_000, 100.0, 2.0), (6_000_000, 100.0, 2.0), (9_000_000, 150.0, 2.0)];
        let peak = |res: &Value| res["primary_peak_hz"].as_f64().unwrap_or_else(|| panic!("{res}"));
        let all: Vec<(u64, f64, f64)> = ground.iter().chain(&air).copied().collect();
        let log = batch_flight(&[], &all);
        let res = filter_review_bytes(&log, None, None);
        assert!((peak(&res) - 100.0).abs() < 4.0, "{res}");
        assert!(res["source"].as_str().unwrap().contains("4 batches averaged"), "{res}");
        let late = filter_review_bytes(&log, Some(8_000_000), Some(11_000_000));
        assert!((peak(&late) - 150.0).abs() < 4.0, "{late}");
        let idle = filter_review_bytes(&batch_flight(&[], &ground), None, None);
        assert_eq!(idle["ok"], json!(false), "{idle}");
        assert!(idle["error"].as_str().unwrap().starts_with("No gyro records in flight"), "{idle}");
    }

    #[test]
    fn a_copter_that_only_ran_its_motors_on_the_ground_did_not_fly() {
        // ArduCopter logs each takeoff. Armed from 1 s to 13 s with its motors idling, and no takeoff in the log.
        let (mut head, phases) = phase_log(1_000_000, None, None, 13_000_000);
        push_fmt(&mut head, 26, "MSG", "QZ", "TimeUS,Message");
        push_fmt(&mut head, 21, "VIBE", "QBfffI", "TimeUS,IMU,VibeX,VibeY,VibeZ,Clip");
        push_fmt(&mut head, 248, "ISBH", "QHBBHHQf", "TimeUS,N,type,instance,mul,smp_cnt,SampleUS,smp_rate");
        push_fmt(&mut head, 249, "ISBD", "QHHaaa", "TimeUS,N,seqno,x,y,z");
        let log = |firmware: &str| {
            let mut rows = batches_at(&[(4_000_000, 60.0, 2.0), (6_000_000, 60.0, 2.0)]);
            rows.push(msg_at(1, firmware));
            rows.extend((0..100u64).map(|i| row_at(2_000_000 + i * 100_000, 21, "QBfffI", &[(2_000_000 + i * 100_000) as f64, 0.0, 80.0, 80.0, 80.0, 0.0])));
            assemble(head.clone(), phases.clone(), rows)
        };
        let down = log("ArduCopter V4.8.0 (01234567)");
        assert_eq!(audit_bytes(&down)["health"]["status"], json!("NOT_ASSESSED"));
        assert!(filter_review_bytes(&down, None, None)["error"].as_str().unwrap().starts_with("No gyro records in flight"));
        // Another vehicle does not log its takeoffs that way: its armed time is the flight.
        let other = log("ArduPlane V4.8.0 (01234567)");
        assert_eq!(audit_bytes(&other)["health"]["categories"]["vibrations"]["status"], json!("FAIL"));
        assert_eq!(filter_review_bytes(&other, None, None)["ok"], json!(true));
    }

    #[test]
    fn filter_review_proposes_a_notch_mode_the_vehicle_has() {
        let air = [(4_000_000, 100.0, 5.0), (5_000_000, 100.0, 5.0), (6_000_000, 100.0, 5.0)];
        let mode = |params: &[(&str, f32)]| {
            let mut all = vec![("INS_HNTCH_ENABLE", 0.0), ("INS_GYRO_FILTER", 20.0)];
            all.extend_from_slice(params);
            let res = filter_review_bytes(&batch_flight(&all, &air), None, None);
            assert_eq!(res["needs_update"], json!(true), "{res}");
            assert!(res["simulation"]["proposed_phase_delay_ms"].as_f64().unwrap() < res["simulation"]["current_phase_delay_ms"].as_f64().unwrap(), "{res}");
            res["proposed_params"]["INS_HNTCH_MODE"].clone()
        };
        // A throttle notch on a multirotor or a VTOL plane; a plane without VTOL motors gives it no throttle.
        assert_eq!(mode(&[]), json!(1.0));
        assert_eq!(mode(&[("RLL2SRV_TCONST", 0.5)]), json!(0.0));
        assert_eq!(mode(&[("RLL2SRV_TCONST", 0.5), ("Q_ENABLE", 1.0)]), json!(1.0));
        // A rover without its throttle in the log leaves nothing to set the reference from.
        assert_eq!(mode(&[("ATC_STR_RAT_P", 0.2)]), json!(0.0));
    }

    #[test]
    fn filter_review_reads_a_rovers_throttle() {
        let air = [(4_000_000, 100.0, 5.0), (5_000_000, 100.0, 5.0), (6_000_000, 100.0, 5.0)];
        let (mut head, phases) = short_flight(&[("ATC_STR_RAT_P", 0.2), ("INS_HNTCH_ENABLE", 0.0), ("INS_GYRO_FILTER", 20.0)]);
        push_fmt(&mut head, 248, "ISBH", "QHBBHHQf", "TimeUS,N,type,instance,mul,smp_cnt,SampleUS,smp_rate");
        push_fmt(&mut head, 249, "ISBD", "QHHaaa", "TimeUS,N,seqno,x,y,z");
        push_fmt(&mut head, 27, "THR", "Qhffff", "TimeUS,ThrIn,ThrOut,DesSpeed,Speed,AccX");
        let mut rows = batches_at(&air);
        // Reverse counts as much as forward.
        rows.extend((0..80u64).map(|i| {
            let us = 2_000_000 + i * 100_000;
            row_at(us, 27, "Qhffff", &[us as f64, 500.0, if i % 2 == 0 { 55.0 } else { -55.0 }, 2.0, 2.0, 0.0])
        }));
        let res = filter_review_bytes(&assemble(head, phases, rows), None, None);
        assert_eq!((&res["ok"], &res["driving_throttle"], &res["estimated_hover_throttle"]), (&json!(true), &json!(0.55), &Value::Null), "{res}");
        let proposed = &res["proposed_params"];
        assert_eq!((&proposed["INS_HNTCH_MODE"], &proposed["INS_HNTCH_REF"]), (&json!(1.0), &json!(0.55)), "{proposed}");
    }

    #[test]
    fn audit_judges_a_log_that_starts_armed() {
        // A log file that a long flight rotated: no arm record, only the disarm at 10 s. ArduPilot
        // logs arming when it changes, so the vehicle was armed from the first record. A 3S pack
        // at 10.5 V resting sags 3 V: 1.0 V per cell, not 1.5 on 2S.
        let mut head = Vec::new();
        push_fmt(&mut head, 10, "ARM", "QBI", "TimeUS,ArmState,ArmChecks");
        push_fmt(&mut head, EV_FMT.0, EV_FMT.1, EV_FMT.2, EV_FMT.3);
        push_fmt(&mut head, 21, "VIBE", "QBfffI", "TimeUS,IMU,VibeX,VibeY,VibeZ,Clip");
        push_fmt(&mut head, 23, "BAT", BAT.0, BAT.1);
        let mut rows = Vec::new();
        for i in 0..100u64 {
            let us = i * 100_000 + 1;
            rows.push(row_at(us, 21, "QBfffI", &[us as f64, 0.0, 70.0, 10.0, 10.0, 0.0]));
            let volt = if (3_000_000..6_000_000).contains(&us) { 7.5 } else { 10.4 };
            rows.push(row_at(us, 23, BAT.0, &[us as f64, 0.0, volt, 10.5, 10.0, 0.0, 0.0, 25.0, 0.01, 80.0, 1.0, 0.0]));
        }
        let mut disarm = Vec::new();
        arm_row(&mut disarm, 10_000_000, 0);
        push_row(&mut disarm, EV_FMT.0, EV_FMT.2, &[10_000_000.0, 11.0]);
        rows.push((10_000_000, disarm));
        let res = audit_bytes(&assemble(head, Vec::new(), rows));
        assert_eq!(res["flight"]["phases"], json!("armed"), "{}", res["flight"]);
        assert_eq!(res["flight"]["in_air_s"], json!(10.0), "{}", res["flight"]);
        assert_eq!(res["health"]["categories"]["vibrations"]["status"], json!("FAIL"), "{res}");
        assert_eq!(res["power"]["batteries"][0]["cells_estimated"], json!(3), "{}", res["power"]);
        let messages = issue_messages(&res);
        assert!(messages.iter().any(|m| m.starts_with("Battery 1 sagged 1.00 V per cell at its peak load (3.00 V on 3S")), "{messages:?}");
    }

    #[test]
    fn audit_reads_battery_sag_and_c_rate_from_the_autopilots_own_estimate() {
        // Armed from 1 s to 13 s, no land detector: armed time is the flight. Battery 1 is a 4S
        // pack with 60 mΩ; 40 A for 2 s sags it 2.4 V, 0.6 V per cell, and is 40C of 1000 mAh.
        let (mut head, phases) = phase_log(1_000_000, None, None, 13_000_000);
        push_fmt(&mut head, 23, "BAT", BAT.0, BAT.1);
        push_fmt(&mut head, 24, "PARM", "QNf", "TimeUS,Name,Value");
        let mut name = [0u8; 16];
        name[..13].copy_from_slice(b"BATT_CAPACITY");
        head.extend_from_slice(&[HEAD1, HEAD2, 24]);
        head.extend_from_slice(&0u64.to_le_bytes());
        head.extend_from_slice(&name);
        head.extend_from_slice(&1000f32.to_le_bytes());
        let mut rows = Vec::new();
        for i in 0..130u64 {
            let us = i * 100_000 + 1;
            let t = us as f64 / 1e6;
            // Before arming a bench load draws 100 A; that is not the flight.
            let curr = if t < 1.0 { 100.0 } else if (6.0..8.0).contains(&t) { 40.0 } else { 10.0 };
            let (rest, res) = (16.6, 0.06);
            rows.push(row_at(us, 23, BAT.0, &[us as f64, 0.0, rest - curr * res, rest, curr, 0.0, 0.0, 25.0, res, 80.0, 1.0, 0.0]));
            // Battery 2 has no capacity set and a light load.
            rows.push(row_at(us, 23, BAT.0, &[us as f64, 1.0, 12.5, 12.6, 1.0, 0.0, 0.0, 25.0, 0.1, 80.0, 1.0, 0.0]));
        }
        let res = audit_bytes(&assemble(head, phases, rows));
        let messages = issue_messages(&res);
        assert!(messages.iter().any(|m| m.starts_with("Battery 1 sagged 0.60 V per cell at its peak load (2.40 V on 4S")), "{messages:?}");
        assert!(messages.iter().any(|m| m.starts_with("Battery 1 drew 40.0 A for 1 s") && m.contains("40.0C of BATT_CAPACITY 1000 mAh")), "{messages:?}");
        assert!(messages.iter().all(|m| !m.starts_with("Battery 2")), "{messages:?}");
        let bats = &res["power"]["batteries"];
        assert_eq!(bats[0]["cells_estimated"], json!(4), "{bats}");
        assert_eq!(bats[0]["peak_c_rate"], json!(40.0), "{bats}");
        assert_eq!(bats[0]["max_resistance_mohm"], json!(60.0), "{bats}");
        assert_eq!(bats[1]["capacity_mah"], Value::Null, "{bats}");
        assert_eq!(bats[1]["cells_estimated"], json!(3), "{bats}");
        assert_eq!(res["health"]["categories"]["power"]["status"], json!("WARN"), "{res}");
    }

    #[test]
    fn audit_reads_gps_in_flight_and_hdop_held_for_two_seconds() {
        // Armed at 1 s, airborne from 3 s to 14 s. On the pad the fix is still coming in.
        let (mut head, phases) = phase_log(1_000_000, Some(3_000_000), Some(14_000_000), 15_000_000);
        push_fmt(&mut head, 25, "GPS", "QBBf", "TimeUS,Status,NSats,HDop");
        let rows = (0..150u64).map(|i| {
            let us = i * 100_000 + 1;
            let t = us as f64 / 1e6;
            let (fix, sats) = if t < 2.0 { (1.0, 4.0) } else { (3.0, 14.0) };
            // One sample of 5.0 is not the level; 3.0 for 3 s is.
            let hdop = if t < 2.0 { 9.0 } else if (5.0..5.1).contains(&t) { 5.0 } else if (9.0..12.0).contains(&t) { 3.0 } else { 0.9 };
            row_at(us, 25, "QBBf", &[us as f64, fix, sats, hdop])
        }).collect();
        let res = audit_bytes(&assemble(head, phases, rows));
        let nav = &res["navigation"];
        assert_eq!(nav["armed_min_fix_type"], json!(3), "{nav}");
        assert_eq!(nav["armed_min_gps_sats"], json!(14), "{nav}");
        assert_eq!(nav["armed_max_gps_hdop"], json!(3.0), "{nav}");
        let messages = issue_messages(&res);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].starts_with("Elevated GPS HDop in flight: 3.0 held for 2 s"), "{messages:?}");
    }

    #[test]
    fn the_response_of_a_flight_comes_from_its_pid_reviews() {
        let call = |axis: &str, start: Option<u64>| json!({ "tool": "log_pid_review", "args": tool_args(Some(axis), start, start.map(|s| s + 10)), "ok": true });
        let review = |pace: &str, rise: f64, overshoot: f64| json!({
            "ok": true, "controller": "copter", "pace": pace, "metrics": { "rise_time_ms": rise, "overshoot_pct": overshoot },
        });
        let bare = |controller: &str, why: &str| json!({ "ok": true, "controller": controller, "pace": null, "unmeasured": why, "metrics": { "overshoot_pct": 68.0 } });
        let of = |calls: Vec<Value>, results: Vec<(String, Value)>| responses(&json!(calls), &Value::Object(results.into_iter().collect()));
        let key = |axis: &str, start: Option<u64>| tool_key("log_pid_review", Some(axis), start, start.map(|s| s + 10));

        // The whole flight did not settle on an answer; the System ID run on that axis did.
        let got = of(
            vec![call("roll", None), call("pitch", None), call("yaw", None), call("pitch", Some(5))],
            vec![
                (key("roll", None), review("sound", 20.0, 3.0)),
                (key("pitch", None), bare("copter", "moves")),
                (key("yaw", None), review("slow", 126.2, 0.0)),
                (key("pitch", Some(5)), review("swings", 16.9, 59.4)),
            ],
        );
        assert_eq!(got, vec![
            json!({ "axis": "roll", "gains": "ATC_RAT_RLL_", "pace": "sound", "zone": "good", "rise_ms": 20.0, "overshoot_pct": 3.0 }),
            json!({ "axis": "pitch", "gains": "ATC_RAT_PIT_", "pace": "swings", "zone": "bad", "rise_ms": 16.9, "overshoot_pct": 59.4 }),
            json!({ "axis": "yaw", "gains": "ATC_RAT_YAW_", "pace": "slow", "zone": "fair", "rise_ms": 126.2, "overshoot_pct": 0.0 }),
        ]);
        let got = of(vec![call("roll", None)], vec![(key("roll", None), review("sound", 20.0, 12.0))]);
        assert_eq!(got[0]["zone"], json!("fair"));

        // Nothing measured: the review says why, and the overshoot it could not establish is not passed on.
        let got = of(vec![call("roll", None)], vec![(key("roll", None), bare("fixed wing", "gaps"))]);
        assert_eq!(got, vec![json!({ "axis": "roll", "gains": "RLL_RATE_", "pace": null, "why": "gaps" })]);
        let got = of(vec![call("pitch", None)], vec![(key("pitch", None), bare("quadplane VTOL", "moves"))]);
        assert_eq!(got[0]["gains"], json!("Q_A_RAT_PIT_"));
        // A review the assistant asked for is not one of this app's calls, and a loop not in the log has no line.
        assert!(of(vec![call("roll", None)], vec![(key("roll", Some(7)), review("sound", 20.0, 8.0))]).is_empty());
    }
}
