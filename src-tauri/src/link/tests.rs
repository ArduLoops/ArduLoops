// Tests.


#[cfg(test)]
mod script_names {
    use super::{parse_dir_entries, script_file_name};

    #[test]
    fn a_script_name_is_one_lua_file() {
        assert!(script_file_name("hello.lua").is_ok());
        assert!(script_file_name("Hello_1.lua").is_ok());
        assert!(script_file_name("../hello.lua").is_err());
        assert!(script_file_name("scripts/hello.lua").is_err());
        assert!(script_file_name("hello.txt").is_err());
        assert!(script_file_name(".lua").is_err());
    }

    #[test]
    fn a_directory_page_keeps_files() {
        let raw = b"Fhello.lua\t12\0Dmodules\0Fskip\0";
        let rows = parse_dir_entries(raw);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].kind, 'F');
        assert_eq!(rows[0].name, "hello.lua");
        assert_eq!(rows[0].bytes, 12);
        assert_eq!(rows[1].kind, 'D');
        assert_eq!(rows[1].name, "modules");
    }
}


#[cfg(test)]
mod normalize_tests {
    use super::normalize_link;

    #[test]
    fn mavlink_udp_port_is_not_tcp() {
        assert_eq!(
            normalize_link("192.168.1.20:14550"),
            "udpout:192.168.1.20:14550"
        );
        assert_eq!(
            normalize_link("tcpout:192.168.1.20:5760"),
            "tcpout:192.168.1.20:5760"
        );
        assert_eq!(normalize_link("udp:14550"), "udpin:0.0.0.0:14550");
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use super::*;
    use mavlink::dialects::ardupilotmega::{MavResult, COMMAND_ACK_DATA, OPTICAL_FLOW_DATA};

    #[test]
    fn flowhold_mode_roundtrip() {
        assert_eq!(mode_custom("copter", "FLOWHOLD"), Some(22));
        assert_eq!(copter_mode(22), "FLOWHOLD");
        assert_eq!(mode_custom("plane", "FLOWHOLD"), None);
        assert_eq!(mode_custom("copter", "TYPO"), None);
    }

    #[test]
    fn mode_tables_cover_every_mode() {
        // The old short table had no SPORT, ZIGZAG or any Q mode.
        assert_eq!(mode_custom("copter", "SPORT"), Some(13));
        assert_eq!(mode_custom("copter", "ZIGZAG"), Some(24));
        assert_eq!(mode_custom("plane", "QHOVER"), Some(18));
        assert_eq!(mode_custom("plane", "FLY_BY_WIRE_A"), Some(5));
        assert_eq!(mode_custom("plane", "ALT_HOLD"), None);
        assert_eq!(mode_custom("rover", "STEERING"), Some(3));
        assert_eq!(mode_custom("rover", "SMART_RTL"), Some(12));
        assert_eq!(mode_custom("rover", "ALT_HOLD"), None);
        assert_eq!(rover_mode(2), "mode2");
        assert_eq!(mode_label("rover", 12, "Smart RTL"), "SMART_RTL");
    }

    #[test]
    fn vehicle_mode_list_names_and_numbers() {
        // A known number keeps the table's name; an unknown one (a Lua mode) takes the vehicle's.
        assert_eq!(mode_label("copter", 2, "Alt Hold"), "ALT_HOLD");
        assert_eq!(mode_label("plane", 5, "Fly By Wire A"), "FBWA");
        assert_eq!(mode_label("copter", 41, "Ship Landing"), "SHIP_LANDING");
        let mut s = Sample::empty();
        s.frame = "copter".into();
        assert_eq!(mode_number(&s, "SPORT"), Some(13));
        s.modes = vec![
            ModeRow { at: 1, n: 0, name: "STABILIZE".into(), pick: true },
            ModeRow { at: 2, n: 41, name: "SHIP_LANDING".into(), pick: true },
        ];
        assert_eq!(mode_number(&s, "SHIP_LANDING"), Some(41));
        assert_eq!(mode_number(&s, "MODE41"), Some(41));
        assert_eq!(mode_number(&s, "MODE40"), None);
        // A name the list does not hold falls back to the tables.
        assert_eq!(mode_number(&s, "LOITER"), Some(5));
    }

    fn mode_msg(at: u8, total: u8, n: u32, pick: bool) -> MavMessage {
        MavMessage::AVAILABLE_MODES(mavlink::dialects::ardupilotmega::AVAILABLE_MODES_DATA {
            custom_mode: n,
            properties: if pick { MavModeProperty::empty() } else { MavModeProperty::MAV_MODE_PROPERTY_NOT_USER_SELECTABLE },
            number_modes: total,
            mode_index: at,
            ..Default::default()
        })
    }

    #[test]
    fn a_mode_refresh_keeps_the_rows_until_new_answers_come() {
        let mut st = LinkState::new();
        st.sample.frame = "copter".into();
        let hdr = MavHeader { system_id: 1, component_id: st.target_component, sequence: 0 };
        for (at, n) in [(1, 0), (2, 5), (3, 23)] {
            handle_msg(&mut st, &hdr, mode_msg(at, 3, n, n != 23));
        }
        assert_eq!(next_mode_index(&st), None);
        assert!(!st.sample.modes[2].pick);
        // The first monitor message already means a change: the firmware does not send it before one.
        handle_msg(&mut st, &hdr, MavMessage::AVAILABLE_MODES_MONITOR(mavlink::dialects::ardupilotmega::AVAILABLE_MODES_MONITOR_DATA { seq: 1 }));
        assert_eq!(st.sample.modes.len(), 3);
        st.modes_cursor = 0;
        assert_eq!(next_mode_index(&st), Some(1));
        for (at, n) in [(1, 0), (2, 5), (3, 23)] {
            handle_msg(&mut st, &hdr, mode_msg(at, 3, n, true));
        }
        assert_eq!(next_mode_index(&st), None);
        assert!(st.sample.modes[2].pick);
        // The same sequence repeats every few seconds and asks nothing.
        handle_msg(&mut st, &hdr, MavMessage::AVAILABLE_MODES_MONITOR(mavlink::dialects::ardupilotmega::AVAILABLE_MODES_MONITOR_DATA { seq: 1 }));
        assert_eq!(next_mode_index(&st), None);
        // A shorter list drops the rows past its end.
        refresh_modes(&mut st);
        handle_msg(&mut st, &hdr, mode_msg(1, 2, 0, true));
        assert_eq!(st.sample.modes.len(), 2);
        assert_eq!(st.modes_stale, vec![2]);
    }

    #[test]
    fn another_vehicle_type_behind_the_link_is_flagged() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_GROUND_ROVER, 0, MavState::MAV_STATE_ACTIVE, false));
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_SURFACE_BOAT, 0, MavState::MAV_STATE_ACTIVE, false));
        assert!(!st.other_vehicle, "a boat is a rover too");
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_QUADROTOR, 0, MavState::MAV_STATE_ACTIVE, false));
        assert!(st.other_vehicle);
    }

    /// A rover that is still sending its list when the app connects must not get a copter's names.
    #[test]
    fn a_mode_list_before_the_first_heartbeat_is_left_out() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: st.target_component, sequence: 0 };
        handle_msg(&mut st, &hdr, mode_msg(1, 3, 0, true));
        assert!(st.sample.modes.is_empty());
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_GROUND_ROVER, 0, MavState::MAV_STATE_ACTIVE, false));
        handle_msg(&mut st, &hdr, mode_msg(1, 3, 0, true));
        assert_eq!((st.sample.mode.as_str(), st.sample.modes[0].name.as_str()), ("MANUAL", "MANUAL"));
    }

    #[test]
    fn a_refresh_without_a_list_tries_twice_more() {
        let mut st = LinkState::new();
        st.modes_asks = MODES_FIRST_TRIES;
        refresh_modes(&mut st);
        assert_eq!(st.modes_asks, MODES_FIRST_TRIES - 2);
    }

    #[test]
    fn a_guided_target_keeps_centimetres() {
        let go = guided_command(1, 1, GuidedOrder::Goto { lat: -35.3632621, lon: 149.1652374, alt: 25.0 });
        assert_eq!(go.command, MavCmd::MAV_CMD_DO_REPOSITION);
        assert_eq!((go.x, go.y, go.z), (-353632621, 1491652374, 25.0));
        assert_eq!(go.param2, 1.0);
        // Home is above sea level: a relative altitude here would move the height of the ground.
        let home = guided_command(1, 1, GuidedOrder::Home { lat: 1.0, lon: 2.0, amsl: 584.0 });
        assert_eq!((home.frame, home.z, home.param1), (MavFrame::MAV_FRAME_GLOBAL, 584.0, 0.0));
        assert_eq!(guided_command(1, 1, GuidedOrder::Speed { ms: 7.0, air: false }).param1, 1.0);
        let up = guided_command(1, 1, GuidedOrder::Takeoff { alt: 10.0 });
        assert_eq!((up.command, up.x, up.y, up.z), (MavCmd::MAV_CMD_NAV_TAKEOFF, 0, 0, 10.0));
        assert_eq!(up.frame, MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT);
    }

    #[test]
    fn flying_comes_from_the_heartbeat_and_survives_a_failsafe() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        let mut beat = |status| {
            handle_msg(
                &mut st,
                &hdr,
                MavMessage::HEARTBEAT(HEARTBEAT_DATA {
                    mavtype: MavType::MAV_TYPE_QUADROTOR,
                    autopilot: MavAutopilot::MAV_AUTOPILOT_ARDUPILOTMEGA,
                    system_status: status,
                    ..Default::default()
                }),
            );
            st.sample.flying
        };
        assert_eq!(beat(MavState::MAV_STATE_CRITICAL), None);
        assert_eq!(beat(MavState::MAV_STATE_STANDBY), Some(false));
        assert_eq!(beat(MavState::MAV_STATE_ACTIVE), Some(true));
        assert_eq!(beat(MavState::MAV_STATE_CRITICAL), Some(true));
    }

    fn rover_beat(kind: MavType, mode: u32, status: MavState, guided: bool) -> MavMessage {
        let auto = if guided { MavModeFlag::MAV_MODE_FLAG_GUIDED_ENABLED } else { MavModeFlag::empty() };
        MavMessage::HEARTBEAT(HEARTBEAT_DATA {
            mavtype: kind,
            autopilot: MavAutopilot::MAV_AUTOPILOT_ARDUPILOTMEGA,
            system_status: status,
            custom_mode: mode,
            base_mode: MavModeFlag::MAV_MODE_FLAG_CUSTOM_MODE_ENABLED | auto,
            ..Default::default()
        })
    }

    #[test]
    fn a_rover_and_a_boat_link_as_a_rover() {
        for kind in [MavType::MAV_TYPE_GROUND_ROVER, MavType::MAV_TYPE_SURFACE_BOAT] {
            let mut st = LinkState::new();
            let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
            handle_msg(&mut st, &hdr, rover_beat(kind, 10, MavState::MAV_STATE_ACTIVE, true));
            assert_eq!((st.sample.ok, st.sample.frame.as_str(), st.sample.mode.as_str()), (true, "rover", "AUTO"));
            // HOLD reports STANDBY and every other mode ACTIVE: neither is about the ground.
            assert_eq!(st.sample.flying, None);
            handle_msg(&mut st, &hdr, rover_beat(kind, 4, MavState::MAV_STATE_STANDBY, false));
            assert_eq!((st.sample.mode.as_str(), st.sample.flying), ("HOLD", None));
        }
    }

    #[test]
    fn rover_controllers_fill_the_turn_and_speed_fields() {
        use mavlink::dialects::ardupilotmega::{NAV_CONTROLLER_OUTPUT_DATA, PID_TUNING_DATA};
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        let pid = |axis, desired, achieved| MavMessage::PID_TUNING(PID_TUNING_DATA { axis, desired, achieved, FF: 0.4, P: 0.1, ..Default::default() });
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_GROUND_ROVER, 10, MavState::MAV_STATE_ACTIVE, true));
        handle_msg(&mut st, &hdr, pid(PidTuningAxis::PID_TUNING_STEER, 30.0, 25.0));
        handle_msg(&mut st, &hdr, pid(PidTuningAxis::PID_TUNING_ACCZ, 5.0, -1.0));
        // Degrees per second come as degrees per second, and the speed keeps its sign.
        assert_eq!((st.sample.yaw_des, st.sample.yaw_rate), (Some(30.0), 25.0));
        assert_eq!((st.sample.spd_des, st.sample.spd), (Some(5.0), Some(-1.0)));
        assert!((st.sample.yaw_ff.unwrap() - 0.4).abs() < 1e-6);
        let nav = NAV_CONTROLLER_OUTPUT_DATA { nav_bearing: -90, wp_dist: 12, xtrack_error: -1.5, ..Default::default() };
        handle_msg(&mut st, &hdr, MavMessage::NAV_CONTROLLER_OUTPUT(nav));
        assert_eq!((st.sample.nav_hdg, st.sample.wp_dist, st.sample.xtrack), (Some(270.0), Some(12.0), Some(-1.5)));
        assert_eq!((st.sample.tar, st.sample.pitch_tar, st.sample.alt_tar), (None, None, None));
        // Out of an autopilot mode the message stops, so its last targets go.
        handle_msg(&mut st, &hdr, rover_beat(MavType::MAV_TYPE_GROUND_ROVER, 0, MavState::MAV_STATE_ACTIVE, false));
        assert_eq!((st.sample.nav_hdg, st.sample.wp_dist, st.sample.xtrack), (None, None, None));
    }

    #[test]
    fn a_plane_nosewheel_does_not_read_as_yaw() {
        use mavlink::dialects::ardupilotmega::PID_TUNING_DATA;
        let mut st = LinkState::new();
        st.sample.frame = "plane".into();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(&mut st, &hdr, MavMessage::PID_TUNING(PID_TUNING_DATA { axis: PidTuningAxis::PID_TUNING_STEER, desired: 9.0, ..Default::default() }));
        assert_eq!(st.sample.yaw_des, None);
    }

    /// VFR_HUD carries the size of the throttle: the sign comes from the live outputs.
    #[test]
    fn a_rovers_throttle_has_the_sign_of_its_motors() {
        let mut s = Sample { frame: "rover".into(), ..Sample::empty() };
        let set = |s: &mut Sample, params: &[(&str, f64)], raw: &[(u8, f64)]| {
            s.params.clear();
            s.live_nums.clear();
            for (name, v) in params {
                s.params.insert((*name).into(), *v);
            }
            for (out, pwm) in raw {
                s.live_nums.insert(format!("SERVO_OUTPUT_RAW.servo{out}_raw"), *pwm);
            }
        };
        assert!(!drives_back(&s), "nothing has arrived yet");
        set(&mut s, &[("SERVO1_FUNCTION", 26.0), ("SERVO3_FUNCTION", 70.0)], &[(1, 1100.0), (3, 1600.0)]);
        assert!(!drives_back(&s), "a steering output is no throttle");
        set(&mut s, &[("SERVO1_FUNCTION", 26.0), ("SERVO3_FUNCTION", 70.0)], &[(1, 1900.0), (3, 1400.0)]);
        assert!(drives_back(&s));
        set(&mut s, &[("SERVO3_FUNCTION", 70.0), ("SERVO3_REVERSED", 1.0)], &[(3, 1400.0)]);
        assert!(!drives_back(&s));
        set(&mut s, &[("SERVO1_FUNCTION", 73.0), ("SERVO3_FUNCTION", 74.0)], &[(1, 1300.0), (3, 1600.0)]);
        assert!(drives_back(&s), "it turns while it backs up");
        // The + frame: motors 2 and 4 drive ahead, 1 and 3 sideways.
        set(&mut s, &[("FRAME_TYPE", 3.0), ("SERVO1_FUNCTION", 33.0), ("SERVO2_FUNCTION", 34.0), ("SERVO3_FUNCTION", 35.0), ("SERVO4_FUNCTION", 36.0)], &[(1, 1900.0), (2, 1400.0), (3, 1900.0), (4, 1400.0)]);
        assert!(drives_back(&s));
        s.frame = "copter".into();
        assert!(!drives_back(&s));
    }

    #[test]
    fn a_rovers_stick_is_read_from_its_calibration() {
        let mut s = Sample { frame: "rover".into(), ..Sample::empty() };
        assert_eq!((rover_stick(&s, "roll", 1750), rover_stick(&s, "throttle", 1500)), (50.0, 0.0), "before the parameters arrive");
        for (name, v) in [("RC3_MIN", 1000.0), ("RC3_MAX", 1900.0), ("RC3_TRIM", 1100.0), ("RC3_DZ", 30.0)] {
            s.params.insert(name.into(), v);
        }
        assert_eq!((rover_stick(&s, "throttle", 1100), rover_stick(&s, "throttle", 1125)), (0.0, 0.0));
        assert_eq!((rover_stick(&s, "throttle", 1515), rover_stick(&s, "throttle", 2000), rover_stick(&s, "throttle", 1000)), (50.0, 100.0, -100.0));
        s.params.insert("RC3_REVERSED".into(), 1.0);
        assert_eq!(rover_stick(&s, "throttle", 1515), -50.0);
        assert_eq!(throttle_rest(&s), 1100);
    }

    #[test]
    fn a_raw_command_must_be_one_the_dialect_knows() {
        assert!(sendable(192, 0.0).is_some() && sendable(245, 1.0).is_some());
        assert!(sendable(245, 2.0).is_none(), "it erases the storage");
        assert!(sendable(65_000, 0.0).is_none());
    }

    #[test]
    fn a_rover_motor_test_goes_both_ways_and_the_servo_all_the_way() {
        let mut s = Sample::empty();
        s.frame = "copter".into();
        assert!(motor_test_fits(&s, 8, 10.0, 2.0));
        assert!(!motor_test_fits(&s, 1, -10.0, 2.0) && !motor_test_fits(&s, 1, 30.0, 2.0) && !motor_test_fits(&s, 1, 10.0, 5.0));
        s.frame = "rover".into();
        s.params.insert("SERVO1_FUNCTION".into(), 26.0);
        assert!(motor_test_fits(&s, 1, -10.0, 2.0) && motor_test_fits(&s, 2, 100.0, 2.0));
        assert!(!motor_test_fits(&s, 1, 100.0, 2.0) && !motor_test_fits(&s, 5, 10.0, 2.0) && !motor_test_fits(&s, 1, 0.0, 2.0));
        // On an omni frame number 2 is a motor.
        s.params.insert("SERVO1_FUNCTION".into(), 34.0);
        assert!(!motor_test_fits(&s, 2, 100.0, 2.0));
    }

    #[test]
    fn diagnostics_keep_ack_and_live_flow_but_ignore_other_vehicles() {
        let mut st = LinkState::new();
        let hdr = MavHeader {
            system_id: 1,
            component_id: 1,
            sequence: 0,
        };
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::COMMAND_ACK(COMMAND_ACK_DATA {
                command: MavCmd::MAV_CMD_DO_SET_MODE,
                result: MavResult::MAV_RESULT_FAILED,
                ..Default::default()
            }),
        );
        assert_eq!(
            st.sample.events[0]["data"]["command"],
            "MAV_CMD_DO_SET_MODE"
        );
        assert_eq!(st.sample.events[0]["data"]["result"], "MAV_RESULT_FAILED");
        let flow = MavMessage::OPTICAL_FLOW(OPTICAL_FLOW_DATA {
            quality: 123,
            ..Default::default()
        });
        handle_msg(&mut st, &hdr, flow.clone());
        handle_msg(
            &mut st,
            &MavHeader {
                system_id: 2,
                ..hdr
            },
            flow,
        );
        assert_eq!(st.sample.telemetry["OPTICAL_FLOW"]["count"], 1);
        assert_eq!(st.sample.telemetry["OPTICAL_FLOW"]["data"]["quality"], 123);
        assert_eq!(st.sample.flow_q, Some(123.0));
        assert_eq!(st.sample.events.len(), 1);
    }
}

#[cfg(test)]
mod live_buffer_tests {
    use super::{board_interval, handle_msg, live_meta, waits_for_boot, wall_time, with_live_cleared, LinkState, Sample};
    use mavlink::dialects::ardupilotmega::{
        ATTITUDE_DATA, DISTANCE_SENSOR_DATA, ESC_TELEMETRY_1_TO_4_DATA, GLOBAL_POSITION_INT_DATA, OPTICAL_FLOW_DATA,
        RANGEFINDER_DATA, SIM_STATE_DATA, SIMSTATE_DATA, MavMessage,
    };
    use mavlink::MavHeader;

    #[test]
    fn bitflags_and_prearm_lines_reach_the_sample() {
        use mavlink::dialects::ardupilotmega::{
            EkfStatusFlags, MavSeverity, MavSysStatusSensor, EKF_STATUS_REPORT_DATA, STATUSTEXT_DATA, SYS_STATUS_DATA,
        };
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::SYS_STATUS(SYS_STATUS_DATA {
                onboard_control_sensors_health: MavSysStatusSensor::MAV_SYS_STATUS_PREARM_CHECK,
                voltage_battery: 12400,
                ..Default::default()
            }),
        );
        assert_eq!(
            st.sample.live_nums.get("SYS_STATUS.onboard_control_sensors_health"),
            Some(&(MavSysStatusSensor::MAV_SYS_STATUS_PREARM_CHECK.bits() as f64))
        );
        assert_eq!(st.sample.live_nums.get("SYS_STATUS.voltage_battery"), Some(&12400.0));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::EKF_STATUS_REPORT(EKF_STATUS_REPORT_DATA {
                flags: EkfStatusFlags::EKF_ATTITUDE,
                ..Default::default()
            }),
        );
        assert_eq!(st.sample.live_nums.get("EKF_STATUS_REPORT.flags"), Some(&(EkfStatusFlags::EKF_ATTITUDE.bits() as f64)));

        let text = |s: &str| {
            let mut buf = [0u8; 50];
            buf[..s.len()].copy_from_slice(s.as_bytes());
            MavMessage::STATUSTEXT(STATUSTEXT_DATA { severity: MavSeverity::MAV_SEVERITY_CRITICAL, text: buf.into(), ..Default::default() })
        };
        handle_msg(&mut st, &hdr, text("PreArm: Compass not calibrated"));
        handle_msg(&mut st, &hdr, text("PreArm: Battery 1 below minimum arming voltage"));
        handle_msg(&mut st, &hdr, text("PreArm: Compass not calibrated"));
        handle_msg(&mut st, &hdr, text("EKF3 IMU0 is using GPS"));
        let lines: Vec<&str> = st.sample.prearm.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(lines, ["PreArm: Compass not calibrated", "PreArm: Battery 1 below minimum arming voltage"]);
        assert!(st.sample.prearm.iter().all(|line| line.at > 0.0));

        // A skipped check still reports, at DEBUG: kept apart, it does not block.
        let mut buf = [0u8; 50];
        let skipped = "PreArm: Logging failed";
        buf[..skipped.len()].copy_from_slice(skipped.as_bytes());
        handle_msg(&mut st, &hdr, MavMessage::STATUSTEXT(STATUSTEXT_DATA { severity: MavSeverity::MAV_SEVERITY_DEBUG, text: buf.into(), ..Default::default() }));
        assert_eq!(st.sample.prearm.len(), 2);
        assert_eq!(st.sample.prearm_skipped.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), [skipped]);
    }

    #[test]
    fn esc_telemetry_arrays_become_one_number_each() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::ESC_TELEMETRY_1_TO_4(ESC_TELEMETRY_1_TO_4_DATA { voltage: [1580, 1579, 1581, 1580], current: [120, 0, 0, 0], ..Default::default() }),
        );
        assert_eq!(st.sample.live_nums.get("ESC_TELEMETRY_1_TO_4.voltage0"), Some(&1580.0));
        assert_eq!(st.sample.live_nums.get("ESC_TELEMETRY_1_TO_4.current0"), Some(&120.0));
        assert_eq!(st.sample.live_nums.get("ESC_TELEMETRY_1_TO_4.voltage3"), Some(&1580.0));
    }

    #[test]
    fn rangefinder_and_flow_land_on_the_sample() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::DISTANCE_SENSOR(DISTANCE_SENSOR_DATA {
                current_distance: 240,
                ..Default::default()
            }),
        );
        assert_eq!(st.sample.rng_m, Some(2.4));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::RANGEFINDER(RANGEFINDER_DATA {
                distance: 1.5,
                voltage: 1.0,
                ..Default::default()
            }),
        );
        assert_eq!(st.sample.rng_m, Some(1.5));
        assert_eq!(st.sample.rng_v, Some(1.0));
        assert!(st.sample.telemetry.contains_key("RANGEFINDER"));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::OPTICAL_FLOW(OPTICAL_FLOW_DATA {
                flow_comp_m_x: 0.25,
                flow_comp_m_y: -0.5,
                quality: 90,
                ..Default::default()
            }),
        );
        assert_eq!(st.sample.flow_x, Some(0.25));
        assert_eq!(st.sample.flow_y, Some(-0.5));
        assert_eq!(st.sample.flow_q, Some(90.0));
        assert_eq!(st.sample.live_nums.get("OPTICAL_FLOW.quality"), Some(&90.0));
        assert_eq!(st.sample.live_nums.get("OPTICAL_FLOW.flow_comp_m_x"), Some(&0.25));
        assert_eq!(st.sample.live_nums.get("DISTANCE_SENSOR.current_distance"), Some(&240.0));
        assert!(st.sample.live_nums.contains_key("DISTANCE_SENSOR.min_distance"));
        assert_eq!(st.sample.live_nums.get("RANGEFINDER.voltage"), Some(&1.0));
        assert_eq!(st.sample.live_nums.get("RANGEFINDER.distance"), Some(&1.5));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::ATTITUDE(ATTITUDE_DATA { roll: 0.5, ..Default::default() }),
        );
        assert!((st.sample.roll - 0.5_f64.to_degrees()).abs() < 1e-6);
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::GLOBAL_POSITION_INT(GLOBAL_POSITION_INT_DATA {
                lat: -353_632_611,
                lon: 1_491_652_371,
                relative_alt: 12_340,
                ..Default::default()
            }),
        );
        assert!((st.sample.lat.unwrap_or(0.0) + 35.3632611).abs() < 1e-6);
        assert!((st.sample.lon.unwrap_or(0.0) - 149.1652371).abs() < 1e-6);
        assert!((st.sample.alt.unwrap_or(0.0) - 12.34).abs() < 1e-6);
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::SIMSTATE(SIMSTATE_DATA {
                lat: -353_632_000,
                lng: 1_491_652_000,
                ..Default::default()
            }),
        );
        assert!((st.sample.truth_lat.unwrap_or(0.0) + 35.3632).abs() < 1e-6);
        assert!((st.sample.truth_lon.unwrap_or(0.0) - 149.1652).abs() < 1e-6);
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::SIM_STATE(SIM_STATE_DATA {
                lat: -353_632_610.0,
                lon: 1_491_652_300.0,
                ..Default::default()
            }),
        );
        assert!((st.sample.truth_lat.unwrap_or(0.0) + 35.363261).abs() < 1e-4);
        assert!((st.sample.truth_lon.unwrap_or(0.0) - 149.16523).abs() < 1e-4);
        assert_eq!(st.sample.live_nums.get("ATTITUDE.roll"), Some(&0.5));
        assert!(st.sample.live_nums.contains_key("ATTITUDE.rollspeed"));
    }

    #[test]
    fn the_buffer_summarizes_the_window_and_names_a_gap() {
        let now = wall_time();
        let names = vec![
            "DISTANCE_SENSOR.current_distance".to_string(),
            "OPTICAL_FLOW.quality".to_string(),
            "NOT_A_LINE".to_string(),
        ];
        let value = with_live_cleared(|buf| {
            let mut old = Sample::empty();
            old.live_nums.insert("DISTANCE_SENSOR.current_distance".into(), 99.0);
            buf.push_at(&old, now - 120.0);
            let mut a = Sample::empty();
            a.live_nums.insert("DISTANCE_SENSOR.current_distance".into(), 1.0);
            buf.push_at(&a, now - 2.0);
            let mut b = Sample::empty();
            b.live_nums.insert("DISTANCE_SENSOR.current_distance".into(), 3.0);
            buf.push_at(&b, now - 1.0);
            buf.query(&names, 60.0)
        });
        assert_eq!(value["ok"], true);
        assert_eq!(value["samples"], 2);
        assert_eq!(value["lines"][0]["id"], "DISTANCE_SENSOR.current_distance");
        assert_eq!(value["lines"][0]["latest"], 3.0);
        assert_eq!(value["lines"][0]["min"], 1.0);
        assert_eq!(value["lines"][0]["max"], 3.0);
        assert_eq!(value["lines"][0]["mean"], 2.0);
        assert_eq!(value["lines"][0]["n"], 2);
        assert_eq!(value["lines"][0]["points"][1]["t"], 1.0);
        assert_eq!(value["absent"][0]["id"], "OPTICAL_FLOW.quality");
        assert_eq!(value["missing"][0], "NOT_A_LINE");
        assert!(value["lines"][0]["points"].as_array().unwrap().len() <= 24);
        // The unit is the MAVLink definition's: DISTANCE_SENSOR.current_distance is in cm.
        assert_eq!(value["lines"][0]["unit"], "cm");
        assert!(value["note"].as_str().unwrap().contains("MAVLink definition's unit"));
    }

    #[test]
    fn a_value_that_did_not_move_carries_no_points() {
        let now = wall_time();
        let names = vec!["ATTITUDE.roll".to_string()];
        let value = with_live_cleared(|buf| {
            for dt in [3.0, 2.0, 1.0] {
                let mut s = Sample::empty();
                s.live_nums.insert("ATTITUDE.roll".into(), 0.25);
                buf.push_at(&s, now - dt);
            }
            buf.query(&names, 60.0)
        });
        let line = &value["lines"][0];
        assert_eq!(line["latest"], 0.25);
        assert_eq!(line["constant"], true);
        assert_eq!(line["unit"], "rad");
        assert!(line.get("points").is_none());
    }

    #[test]
    fn live_fields_marks_a_sample_that_arrived() {
        let now = wall_time();
        let value = with_live_cleared(|buf| {
            let mut sample = Sample::empty();
            sample.live_nums.insert("DISTANCE_SENSOR.current_distance".into(), 1.5);
            sample.live_nums.insert("NAMED_VALUE_FLOAT.TUT_TICK".into(), 3.5);
            buf.push_at(&sample, now);
            buf.catalog()
        });
        let fields = value["fields"].as_object().unwrap();
        // One key per message; a field with a MAVLink unit carries it after its name.
        assert_eq!(fields["DISTANCE_SENSOR"], serde_json::json!(["current_distance cm"]));
        assert_eq!(fields["NAMED_VALUE_FLOAT"], serde_json::json!(["TUT_TICK"]));
        assert!(fields.get("OPTICAL_FLOW").is_none());
        assert!(value["note"].as_str().unwrap().contains("The key is the message"));
    }

    #[test]
    fn numbered_fields_of_one_kind_are_one_entry() {
        let now = wall_time();
        let value = with_live_cleared(|buf| {
            let mut sample = Sample::empty();
            for i in 0..4 {
                sample.live_nums.insert(format!("ESC_TELEMETRY_1_TO_4.rpm{i}"), 1000.0);
            }
            sample.live_nums.insert("ESC_TELEMETRY_1_TO_4.voltage2".into(), 15.0);
            sample.live_nums.insert("NAMED_VALUE_FLOAT.V01".into(), 1.0);
            buf.push_at(&sample, now);
            buf.catalog()
        });
        let fields = value["fields"].as_object().unwrap();
        assert_eq!(fields["ESC_TELEMETRY_1_TO_4"], serde_json::json!(["rpm0..3 rpm", "voltage2 cV"]));
        // A lone numbered name keeps its spelling.
        assert_eq!(fields["NAMED_VALUE_FLOAT"], serde_json::json!(["V01"]));
    }

    #[test]
    fn a_value_that_moved_only_below_the_rounding_is_constant() {
        let now = wall_time();
        let value = with_live_cleared(|buf| {
            for (k, y) in [0.001_200_01_f64, 0.001_200_02, 0.001_200_03].iter().enumerate() {
                let mut sample = Sample::empty();
                sample.live_nums.insert("ATTITUDE.roll".into(), *y);
                buf.push_at(&sample, now - 2.0 + k as f64 * 0.5);
            }
            buf.query(&["ATTITUDE.roll".into()], 10.0)
        });
        let line = &value["lines"][0];
        assert_eq!(line["constant"], true);
        assert!(line.get("points").is_none());
    }

    #[test]
    fn reboot_reasons_gather_until_the_board_boots_again() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        let attitude = |ms: u32| MavMessage::ATTITUDE(mavlink::dialects::ardupilotmega::ATTITUDE_DATA {
            time_boot_ms: ms, roll: 0.0, pitch: 0.0, yaw: 0.0, rollspeed: 0.0, pitchspeed: 0.0, yawspeed: 0.0,
        });
        let text = |t: &str| {
            let mut buf = [0u8; 50];
            buf[..t.len()].copy_from_slice(t.as_bytes());
            MavMessage::STATUSTEXT(mavlink::dialects::ardupilotmega::STATUSTEXT_DATA {
                severity: mavlink::dialects::ardupilotmega::MavSeverity::MAV_SEVERITY_ERROR,
                text: buf.into(),
                ..Default::default()
            })
        };
        handle_msg(&mut st, &hdr, attitude(600_000));
        handle_msg(&mut st, &hdr, text("No last page of log 7 at top=5CDA or bot=5CD9"));
        handle_msg(&mut st, &hdr, text("No last page of log 7 at top=5CDA or bot=5CD9"));
        handle_msg(&mut st, &hdr, text("PreArm: Compass: reboot required"));
        handle_msg(&mut st, &hdr, text("SystemID Finished"));
        let kinds: Vec<&str> = st.sample.reboot_needed.iter().map(|need| need.kind).collect();
        assert_eq!(kinds, ["log_list", "vehicle"], "{:?}", st.sample.reboot_needed);
        // Time keeps going: still the same boot.
        handle_msg(&mut st, &hdr, attitude(601_000));
        assert_eq!(st.sample.reboot_needed.len(), 2);
        // A new boot starts its clock again.
        handle_msg(&mut st, &hdr, attitude(3_000));
        assert!(st.sample.reboot_needed.is_empty());
    }

    #[test]
    fn a_rovers_radio_failsafe_switched_off_without_a_radio_waits_for_a_boot() {
        let needs = |frame: &str, value: f64, rc: Option<u16>| {
            let mut st = LinkState::new();
            st.sample.frame = frame.into();
            if let Some(thr) = rc {
                st.sample.rc = vec![1500, 1500, thr, 1500];
            }
            waits_for_boot(&st, "FS_THR_ENABLE", value)
        };
        assert!(needs("rover", 0.0, None) && needs("rover", 0.0, Some(0)) && needs("rover", 0.0, Some(900)));
        assert!(!needs("rover", 0.0, Some(1500)) && !needs("rover", 1.0, None) && !needs("copter", 0.0, None));
        // Without the metadata too: it is not read yet on the first link of a vehicle type.
        assert!(waits_for_boot(&LinkState::new(), "BATT_MONITOR", 0.0));
    }

    #[test]
    fn a_message_is_asked_no_faster_than_the_main_loop_allows() {
        let at = |frame: &str, hz: Option<f64>, us: f32| {
            let mut st = LinkState::new();
            st.sample.frame = frame.into();
            if let Some(hz) = hz {
                st.sample.params.insert("SCHED_LOOP_RATE".into(), hz);
            }
            board_interval(&st, us)
        };
        // 0.8 of 50 Hz is one message in 25 ms; ArduPilot refuses 20 ms.
        assert_eq!(at("rover", None, 20_000.0), 25_000.0);
        assert_eq!(at("plane", Some(50.0), 20_000.0), 25_000.0);
        assert_eq!(at("rover", Some(100.0), 20_000.0), 20_000.0);
        assert_eq!(at("copter", Some(400.0), 20_000.0), 20_000.0);
        assert_eq!(at("plane", None, 20_000.0), 20_000.0);
        assert_eq!(at("rover", None, 100_000.0), 100_000.0);
        assert_eq!((at("rover", None, -1.0), at("rover", None, 0.0), at("copter", Some(400.0), 0.0)), (-1.0, 25_000.0, 0.0));
    }

    #[test]
    fn a_named_float_keeps_the_script_name() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::NAMED_VALUE_FLOAT(mavlink::dialects::ardupilotmega::NAMED_VALUE_FLOAT_DATA {
                time_boot_ms: 10,
                value: 3.5,
                name: name10("TUT_TICK"),
            }),
        );
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::NAMED_VALUE_FLOAT(mavlink::dialects::ardupilotmega::NAMED_VALUE_FLOAT_DATA {
                time_boot_ms: 20,
                value: 9.0,
                name: name10("OTHER"),
            }),
        );
        assert_eq!(st.sample.live_nums.get("NAMED_VALUE_FLOAT.TUT_TICK"), Some(&3.5));
        assert_eq!(st.sample.live_nums.get("NAMED_VALUE_FLOAT.OTHER"), Some(&9.0));
        assert!(!st.sample.live_nums.contains_key("NAMED_VALUE_FLOAT.value"));
        assert!(!st.sample.live_nums.contains_key("NAMED_VALUE_FLOAT.time_boot_ms"));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::NAMED_VALUE_INT(mavlink::dialects::ardupilotmega::NAMED_VALUE_INT_DATA {
                time_boot_ms: 30,
                value: 4,
                name: name10("TUT_N"),
            }),
        );
        assert_eq!(st.sample.live_nums.get("NAMED_VALUE_INT.TUT_N"), Some(&4.0));
        handle_msg(
            &mut st,
            &hdr,
            MavMessage::NAMED_VALUE_FLOAT(mavlink::dialects::ardupilotmega::NAMED_VALUE_FLOAT_DATA {
                value: 1.0,
                name: name10("bad name"),
                ..Default::default()
            }),
        );
        assert!(!st.sample.live_nums.keys().any(|key| key.contains("bad")));
        assert!(!st.sample.live_nums.contains_key("NAMED_VALUE_FLOAT.value"));
        let (id, label, _) = live_meta("NAMED_VALUE_FLOAT.TUT_TICK").unwrap();
        assert_eq!(id, "NAMED_VALUE_FLOAT.TUT_TICK");
        assert_eq!(label, "TUT_TICK");
    }

    fn name10(text: &str) -> mavlink::types::CharArray<10> {
        let mut name = [0u8; 10];
        let bytes = text.as_bytes();
        let n = bytes.len().min(10);
        name[..n].copy_from_slice(&bytes[..n]);
        name.into()
    }
}

#[cfg(test)]
mod mag_cal_tests {
    use super::{note_mag_progress, note_mag_report, Sample};

    #[test]
    fn progress_and_report_share_one_slot_per_compass() {
        let mut sample = Sample::empty();
        note_mag_progress(&mut sample, 0, 2, 1, 40, [0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        note_mag_progress(&mut sample, 1, 2, 1, 15, [0; 10]);
        note_mag_progress(&mut sample, 0, 3, 1, 70, [0x0f, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        note_mag_report(
            &mut sample,
            0,
            4,
            1,
            12.5,
            [1.0, 2.0, 3.0],
            [1.1, 0.9, 1.0],
            [0.01, -0.02, 0.0],
        );
        assert_eq!(sample.mag_cal.len(), 2);
        assert_eq!(sample.mag_cal[0].id, 0);
        assert_eq!(sample.mag_cal[0].status, 4);
        assert_eq!(sample.mag_cal[0].pct, 100);
        assert_eq!(sample.mag_cal[0].mask[0], 0x0f);
        assert_eq!(sample.mag_cal[0].fitness, Some(12.5));
        assert_eq!(sample.mag_cal[0].autosaved, Some(1));
        assert_eq!(sample.mag_cal[1].pct, 15);
        assert!(sample.mag_cal[1].fitness.is_none());
    }
}

#[cfg(test)]
mod accel_cal_tests {
    use super::{note_accel_pos, Sample};

    #[test]
    fn only_known_faces_are_stored() {
        let mut sample = Sample::empty();
        note_accel_pos(&mut sample, 2, 10.0);
        assert_eq!(sample.accel_cal.pos, 2);
        note_accel_pos(&mut sample, 99, 11.0);
        assert_eq!(sample.accel_cal.pos, 2);
        note_accel_pos(&mut sample, 16_777_215, 12.0);
        assert_eq!(sample.accel_cal.pos, 16_777_215);
        assert_eq!(sample.accel_cal.at, 12.0);
    }
}

#[cfg(test)]
mod storage_wipe_tests {
    use super::storage_wipe_reason;

    #[test]
    fn format_version_and_flash_erase_bit_are_refused() {
        assert!(storage_wipe_reason("FORMAT_VERSION", 0.0).is_some());
        assert!(storage_wipe_reason("format_version", 120.0).is_some());
        assert!(storage_wipe_reason("BRD_OPTIONS", 16.0).is_some());
        assert!(storage_wipe_reason("BRD_OPTIONS", 17.0).is_some());
        assert!(storage_wipe_reason("BRD_OPTIONS", 1.0).is_none());
        assert!(storage_wipe_reason("FRAME_CLASS", 1.0).is_none());
    }
}

#[cfg(test)]
mod connect_fill_tests {
    use super::{priority_params, PRIORITY_PARAMS};
    use std::collections::HashSet;

    #[test]
    fn live_screen_params_are_named_once() {
        for name in priority_params("rover") {
            assert_eq!(priority_params("rover").iter().filter(|n| *n == name).count(), 1, "{name}");
        }
        assert!(priority_params("rover").contains(&"ATC_STR_RAT_FF"));
        let mut seen = HashSet::new();
        for name in PRIORITY_PARAMS {
            assert!(seen.insert(*name), "{name}");
        }
        assert!(seen.contains("SCR_ENABLE"));
        assert!(seen.contains("ATC_RAT_RLL_P"));
    }
}

#[cfg(test)]
mod param_file_tests {
    use super::parse_param_file;

    #[test]
    fn reads_mission_planner_lines_and_keeps_the_last_duplicate() {
        let parsed = parse_param_file(
            "# ArduLoops\nACRO_BAL_PITCH,1.5\n\nATC_RAT_RLL_P 0.135 # note\nACRO_BAL_PITCH,2\n",
        )
        .unwrap();
        assert_eq!(parsed, vec![
            ("ACRO_BAL_PITCH".into(), 2.0),
            ("ATC_RAT_RLL_P".into(), 0.135),
        ]);
    }

    #[test]
    fn rejects_a_file_with_no_parameters() {
        assert_eq!(
            parse_param_file("# only a comment\n").unwrap_err(),
            "No parameters in this file"
        );
        assert!(parse_param_file("NOT A PARAM LINE").is_err());
    }
}

#[cfg(test)]
mod reboot_wait {
    use super::{reboot_back_at, reboot_clock, reboot_gap, reboot_heartbeat, reboot_started, rebooting, wall_time};

    #[test]
    fn a_reboot_ends_on_a_heartbeat_after_the_gap() {
        let sent = wall_time();
        reboot_started();
        assert!(rebooting());
        // Heartbeats before the link goes quiet are the old boot.
        reboot_heartbeat(wall_time() + 10.0);
        assert!(rebooting());
        reboot_gap();
        reboot_heartbeat(wall_time() - 1.0);
        assert!(rebooting());
        assert!(reboot_back_at() < sent, "not back before the new heartbeat");
        reboot_heartbeat(wall_time() + 1.0);
        assert!(!rebooting());
        assert!(reboot_back_at() >= sent - 0.001, "the return time is what a waiting caller reads");
        // A simulator boots in less than a second: no gap, but its clock starts again.
        reboot_started();
        reboot_clock();
        assert!(!rebooting(), "a new clock ends the reboot without a gap");
    }
}

#[cfg(test)]
mod param_file {
    use super::{parse_param_pack, ParamPack, PCK_MAGIC, PCK_MAGIC_DEFAULTS};

    /// Packs like AP_Filesystem_Param::pack_param, with pad bytes so no value crosses a read.
    fn pack(params: &[(&str, u8, f64)], defaults: bool, read_size: usize) -> Vec<u8> {
        let magic = if defaults { PCK_MAGIC_DEFAULTS } else { PCK_MAGIC };
        let mut out = Vec::new();
        out.extend_from_slice(&magic.to_le_bytes());
        out.extend_from_slice(&(params.len() as u16).to_le_bytes());
        out.extend_from_slice(&(params.len() as u16 + 3).to_le_bytes());
        let mut last = String::new();
        for (name, kind, value) in params {
            let mut common = name.bytes().zip(last.bytes()).take_while(|(a, b)| a == b).count().min(15);
            if common == name.len() {
                common -= 1;
            }
            let rest = &name[common..];
            let raw: Vec<u8> = match kind {
                1 => vec![*value as i8 as u8],
                2 => (*value as i16).to_le_bytes().to_vec(),
                3 => (*value as i32).to_le_bytes().to_vec(),
                _ => (*value as f32).to_le_bytes().to_vec(),
            };
            let with_default = defaults && *kind == 4;
            let len = raw.len() + rest.len() + 2 + if with_default { raw.len() } else { 0 };
            let m = (out.len() + len) % read_size;
            if raw.len() > 1 && m > 0 && m < raw.len() {
                out.extend(std::iter::repeat(0).take(raw.len() - m));
            }
            out.push(kind | if with_default { 1 << 4 } else { 0 });
            out.push(common as u8 | ((rest.len() as u8 - 1) << 4));
            out.extend_from_slice(rest.as_bytes());
            out.extend_from_slice(&raw);
            if with_default {
                // The default of a float is twice its value here, so the two cannot be mixed up.
                out.extend_from_slice(&((*value * 2.0) as f32).to_le_bytes());
            }
            last = name.to_string();
        }
        out
    }

    #[test]
    fn a_packed_file_gives_every_value_in_index_order() {
        let params = [
            ("ATC_RAT_RLL_D", 4, 0.0036),
            ("ATC_RAT_RLL_I", 4, 0.135),
            ("ATC_RAT_RLL_P", 4, 0.135),
            ("FRAME_CLASS", 1, 1.0),
            ("FRAME_TYPE", 1, 1.0),
            ("SERVO1_FUNCTION", 2, 33.0),
            ("SERVO1_MAX", 2, 1900.0),
            ("SYSID_THISMAV", 2, 1.0),
            ("LOG_BITMASK", 3, 176126.0),
            ("TRIM_THROTTLE", 1, -5.0),
        ];
        for read_size in [7usize, 16, 239] {
            for defaults in [false, true] {
                let ParamPack { total, values, defaults: got } = parse_param_pack(&pack(&params, defaults, read_size)).unwrap();
                // A file with defaults gives one for every parameter: its own where the file carries it, else the value.
                assert_eq!(got.len(), if defaults { params.len() } else { 0 });
                for (default, (name, kind, value)) in got.iter().zip(params.iter()) {
                    let want = if *kind == 4 { value * 2.0 } else { *value };
                    assert!((default - want).abs() < 1e-6, "{name}: default {default} != {want}");
                }
                assert_eq!(total, params.len() as u16 + 3);
                assert_eq!(values.len(), params.len());
                for ((name, value), (want, _, want_value)) in values.iter().zip(params.iter()) {
                    assert_eq!(name, want);
                    assert!((value - want_value).abs() < 1e-6, "{name}: {value} != {want_value}");
                }
            }
        }
    }

    #[test]
    fn a_short_or_foreign_file_is_not_trusted() {
        assert!(parse_param_pack(&[0x1b, 0x67]).is_err());
        assert!(parse_param_pack(&[1, 2, 0, 0, 0, 0]).is_err());
        let full = pack(&[("A_ONE", 4, 1.0), ("A_TWO", 4, 2.0)], false, 239);
        // A cut file keeps what arrived whole; the by-index path fills the rest.
        let cut = parse_param_pack(&full[..full.len() - 2]).unwrap();
        assert_eq!(cut.values, vec![("A_ONE".to_string(), 1.0)]);
    }
}

/// Live check against a running SITL: `PCK_URL=tcpout:127.0.0.1:5790 cargo test --lib param_file_live -- --ignored --nocapture`.
/// Downloads every parameter as one file, then again one index at a time, and compares.
#[cfg(test)]
mod param_file_live {
    use super::*;

    fn link(url: &str) -> (Box<dyn MavConnection<MavMessage> + Send + Sync>, LinkState) {
        let conn = open_conn(url).ok().expect("connect");
        let mut st = LinkState::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok((hdr, msg)) = conn.recv() {
                let hb = matches!(msg, MavMessage::HEARTBEAT(_)) && hdr.component_id == 1;
                handle_msg(&mut st, &hdr, msg);
                if hb {
                    st.target_system = hdr.system_id as u8;
                    st.target_component = hdr.component_id;
                    return (conn, st);
                }
            }
        }
        panic!("no heartbeat");
    }

    fn complete(st: &LinkState) -> bool {
        st.sample.param_count > 0 && st.sample.param_indices.len() >= st.sample.param_count as usize
    }

    #[test]
    #[ignore]
    fn param_file_live() {
        let url = std::env::var("PCK_URL").unwrap_or_else(|_| "tcpout:127.0.0.1:5790".into());
        let on_sample: OnSample = Arc::new(|_| {});
        let latest = Mutex::new(Sample::empty());
        let sitl = crate::sitl::SitlCtl::new();

        let (conn, mut st) = link(&url);
        let started = Instant::now();
        let budget = std::env::var("PCK_BUDGET_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(PARAM_FILE_BUDGET);
        let (n, singles) = download_param_file(&*conn, &mut st, &on_sample, &latest, &sitl, budget).expect("param file");
        let file_ms = started.elapsed().as_millis();
        println!("file: {n} of {} params in {file_ms} ms, {singles} single reads, complete={}", st.sample.param_count, complete(&st));
        if std::env::var("PCK_BUDGET_MS").is_ok() {
            // A cut download keeps its first values; the by-index path fills the rest on the same link.
            assert!(n > 0 && !complete(&st));
            st.params_file_tried = true;
            let started = Instant::now();
            while !complete(&st) && started.elapsed() < Duration::from_secs(180) {
                fill_missing_params(&*conn, &mut st, Instant::now(), true);
                if let Ok((hdr, msg)) = conn.recv() {
                    handle_msg(&mut st, &hdr, msg);
                }
            }
            println!("rest by index: {} of {} in {} ms", st.sample.param_indices.len(), st.sample.param_count, started.elapsed().as_millis());
            assert!(complete(&st));
            return;
        }
        assert!(complete(&st));
        let by_file = st.sample.params.clone();
        if std::env::var("PCK_COMPARE").is_err() {
            return;
        }

        // SITL takes one TCP client, so the same link starts over with nothing known.
        let (target_system, target_component) = (st.target_system, st.target_component);
        let mut st = LinkState::new();
        st.target_system = target_system;
        st.target_component = target_component;
        st.sample.heartbeat_at = wall_time();
        st.params_file_tried = true;
        let started = Instant::now();
        while !complete(&st) && started.elapsed() < Duration::from_secs(180) {
            fill_missing_params(&*conn, &mut st, Instant::now(), true);
            if let Ok((hdr, msg)) = conn.recv() {
                handle_msg(&mut st, &hdr, msg);
            }
        }
        let index_ms = started.elapsed().as_millis();
        println!("by index: {} of {} params in {index_ms} ms", st.sample.param_indices.len(), st.sample.param_count);
        assert!(complete(&st));

        // These change on their own after boot. The by-index path also reads a few names that
        // the list hides (SCR_HEAP_SIZE while scripting is off).
        let moves = |name: &str| {
            name.starts_with("STAT_") || name.ends_with("_GND_PRESS") || name == "COMPASS_DEC" || name == "MIS_TOTAL"
        };
        let mut differ = Vec::new();
        for (name, value) in &st.sample.params {
            if moves(name) || priority_params(&st.sample.frame).contains(&name.as_str()) && !by_file.contains_key(name) {
                continue;
            }
            match by_file.get(name) {
                Some(v) if (*v as f32) == (*value as f32) => {}
                other => differ.push(format!("{name}: index {value} file {other:?}")),
            }
        }
        println!("values that differ: {}", differ.len());
        for line in differ.iter().take(10) {
            println!("  {line}");
        }
        assert!(differ.is_empty());
    }
}

#[cfg(test)]
mod param_file_pieces {
    use super::Burst;

    #[test]
    fn pieces_join_up_to_the_first_gap() {
        let mut file = Burst::default();
        file.pieces.insert(0, vec![1, 2, 3]);
        file.pieces.insert(6, vec![7, 8]);
        assert_eq!(file.first_gap(), 3);
        assert_eq!(file.bytes(), vec![1, 2, 3]);
        // A restarted burst overlaps what arrived; the gap closes and the rest joins on.
        file.pieces.insert(2, vec![3, 4, 5, 6]);
        assert_eq!(file.first_gap(), 8);
        assert_eq!(file.bytes(), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }
}

/// The whole connection loop against a running SITL:
/// `PCK_URL=tcpout:127.0.0.1:5790 cargo test --lib param_file_session_live -- --ignored --nocapture`.
#[cfg(test)]
mod param_file_session_live {
    use super::*;

    #[test]
    #[ignore]
    fn param_file_session_live() {
        let url = std::env::var("PCK_URL").unwrap_or_else(|_| "tcpout:127.0.0.1:5790".into());
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        let seen: Arc<Mutex<Vec<(Instant, Sample)>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let on_sample: OnSample = Arc::new(move |s: &Sample| {
            if let Ok(mut g) = sink.lock() {
                g.push((Instant::now(), s.clone()));
            }
        });
        let latest = Arc::new(Mutex::new(Sample::empty()));
        let started = Instant::now();
        let link_url = Arc::new(Mutex::new(url));
        std::thread::spawn(move || run_loop(on_sample, rx, latest, link_url, crate::sitl::SitlCtl::new()));

        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let g = seen.lock().unwrap();
            if let Some((t, s)) = g.last() {
                if t.duration_since(started).as_secs() % 10 == 0 && t.elapsed() < Duration::from_millis(150) {
                    println!("{} s: ok={} {} of {} params, file \"{}\", att_hz {}, {}", t.duration_since(started).as_secs(), s.ok, s.params.len(), s.param_count, s.param_file, s.att_hz, s.detail);
                }
            }
            assert!(Instant::now() < deadline, "parameters did not complete");
            if let Some((_, s)) = g.last() {
                if s.ok && s.param_count > 0 && s.params.len() >= s.param_count as usize {
                    break;
                }
            }
        }
        drop(tx);
        let g = seen.lock().unwrap();
        let at = |pick: &dyn Fn(&Sample) -> bool| g.iter().find(|(_, s)| pick(s)).map(|(t, _)| t.duration_since(started).as_millis());
        let linked = at(&|s| s.ok);
        let attitude = at(&|s| s.att_hz > 0);
        let file = at(&|s| !s.param_file.is_empty());
        let done = at(&|s| s.param_count > 0 && s.params.len() >= s.param_count as usize);
        let (_, last) = g.last().unwrap();
        // The longest stretch with no new attitude while linked: what the download costs the live view.
        let mut pause = 0u128;
        let mut prev: Option<(Instant, f64)> = None;
        for (t, s) in g.iter().filter(|(_, s)| s.ok) {
            if let Some((pt, proll)) = prev {
                if s.roll != proll {
                    pause = pause.max(t.duration_since(pt).as_millis());
                    prev = Some((*t, s.roll));
                }
            } else {
                prev = Some((*t, s.roll));
            }
        }
        println!(
            "linked {linked:?} ms, attitude {attitude:?} ms, file \"{}\" at {file:?} ms, complete {done:?} ms ({} params), longest attitude pause {pause} ms",
            last.param_file,
            last.params.len()
        );
        // Parameter counts the page saw on the way, as the link chip's bar would show them.
        let mut steps: Vec<usize> = Vec::new();
        for (_, s) in g.iter() {
            let n = s.params.len();
            if s.ok && n > 0 && steps.last() != Some(&n) {
                steps.push(n);
            }
        }
        println!("parameter counts on the way: {steps:?}");
        let hz: Vec<u32> = g.iter().filter(|(_, s)| s.ok).map(|(_, s)| s.att_hz).collect();
        println!("att_hz from {} to {}", hz.iter().min().unwrap_or(&0), hz.iter().max().unwrap_or(&0));
        assert!(last.param_file.contains(" in "), "file download did not run: {}", last.param_file);
    }
}

#[cfg(test)]
mod log_end_tests {
    use super::*;

    fn downloading(size: usize) -> LinkState {
        let mut st = LinkState::new();
        let now = Instant::now();
        st.active_log_download = Some(ActiveLogDownload {
            id: 4,
            size,
            bytes: vec![0; size],
            received: vec![0; size.div_ceil(LOG_BLOCK).div_ceil(64)],
            received_chunks: 0,
            started: now,
            last_data: now,
            last_request: now,
            requested: (0, 0),
            tail_seen: false,
            peek_head: 0,
            peek_tail: 0,
            scan_from: std::cell::Cell::new(0),
        });
        st
    }

    fn log_data(st: &mut LinkState, ofs: u32, count: u8) {
        let header = MavHeader { system_id: st.target_system.into(), component_id: st.target_component, sequence: 0 };
        let msg = MavMessage::LOG_DATA(LOG_DATA_DATA { ofs, id: 4, count, data: [7; 90] });
        handle_msg(st, &header, msg);
    }

    #[test]
    fn an_unreadable_log_fails_at_once() {
        let mut st = downloading(246);
        log_data(&mut st, 0, 0);
        assert!(st.active_log_download.is_none());
        let report = st.sample.log_download.expect("report");
        assert!(report.complete);
        assert_eq!(report.error, NO_LOG_DATA);
    }

    #[test]
    fn nearby_gaps_go_in_one_request_and_far_ones_do_not() {
        let mut st = downloading(90 * 100);
        let active = st.active_log_download.as_mut().unwrap();
        for chunk in 0..100 {
            if ![10, 14, 40].contains(&chunk) {
                mark_log_bit(&mut active.received, chunk);
            }
        }
        // 10 and 14 are 4 chunks apart: one request. 40 is far: the next one.
        assert_eq!(next_log_request(active), Some((900, 450)));
        active.requested = (900, 1350);
        assert!(!requested_range_done(active));
        mark_log_bit(&mut active.received, 10);
        mark_log_bit(&mut active.received, 14);
        assert!(requested_range_done(active));
        assert_eq!(next_log_request(active), Some((3600, 90)));
    }

    #[test]
    fn a_fresh_log_is_asked_for_to_its_end_and_a_range_ends_with_its_last_chunk() {
        let mut st = downloading(90 * 2000);
        let active = st.active_log_download.as_mut().unwrap();
        // Nothing read yet: one request for the whole log, not a window.
        assert_eq!(next_log_request(active), Some((0, 90 * 2000)));
        active.requested = (0, 90 * 2000);
        // Chunk 5 is lost on the way; the last chunk arrives, so the board is done with this range.
        for chunk in (0..2000).filter(|c| *c != 5) {
            log_data(&mut st, (chunk * 90) as u32, 90);
        }
        let active = st.active_log_download.as_ref().unwrap();
        assert!(requested_range_done(active));
        assert_eq!(next_log_request(active), Some((450, 90)));
    }

    #[test]
    fn the_last_log_list_stays_until_the_new_one_arrives() {
        let mut st = LinkState::new();
        let header = MavHeader { system_id: st.target_system.into(), component_id: st.target_component, sequence: 0 };
        let entry = |id, num_logs| MavMessage::LOG_ENTRY(LOG_ENTRY_DATA { id, num_logs, last_log_num: num_logs, time_utc: 0, size: 1000 });
        handle_msg(&mut st, &header, entry(1, 2));
        handle_msg(&mut st, &header, entry(2, 2));
        // Asked again: the old rows stay while nothing has come back.
        st.log_list_pending = true;
        assert_eq!(st.sample.logs.iter().map(|l| l.id).collect::<Vec<_>>(), vec![1, 2]);
        // The first entry of the new list replaces them.
        handle_msg(&mut st, &header, entry(3, 1));
        assert_eq!(st.sample.logs.iter().map(|l| l.id).collect::<Vec<_>>(), vec![3]);
        assert!(!st.log_list_pending);
    }

    #[test]
    fn the_gap_search_keeps_up_with_a_long_log() {
        // 15.5 MB: 172k chunks, each checked after every message as the download runs.
        let chunks = 172_000;
        let mut st = downloading(90 * chunks);
        let active = st.active_log_download.as_mut().unwrap();
        active.requested = (0, 90 * chunks);
        let started = Instant::now();
        for chunk in (0..chunks).filter(|c| *c != 100_000) {
            mark_log_bit(&mut active.received, chunk);
            assert!(!log_download_complete(active));
        }
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(!requested_range_done(active));
        assert_eq!(next_log_request(active), Some((90 * 100_000, 90)));
        mark_log_bit(&mut active.received, 100_000);
        assert!(requested_range_done(active));
        assert!(log_download_complete(active));
    }

    #[test]
    fn a_log_shorter_than_listed_completes_where_it_ends() {
        let mut st = downloading(246);
        log_data(&mut st, 0, 90);
        log_data(&mut st, 90, 0);
        let active = st.active_log_download.as_ref().expect("active");
        assert_eq!(active.size, 90);
        assert_eq!(active.bytes.len(), 90);
        assert!(log_download_complete(active));
    }
}

#[cfg(test)]
mod boot_identity_tests {
    use super::{boot_identity, mcu_uid};

    #[test]
    fn the_uid2_bytes_read_as_the_banner_writes_them() {
        let mut uid2 = [0u8; 18];
        uid2[..12].copy_from_slice(&[0x39, 0x00, 0x4B, 0x00, 0x15, 0x51, 0x34, 0x30, 0x39, 0x33, 0x39, 0x37]);
        assert_eq!(mcu_uid(&uid2).as_deref(), Some("004B00393034511537393339"));
        assert_eq!(mcu_uid(&[0; 18]), None);
        assert_eq!(mcu_uid(b"0123456789abcdef01"), None, "SITL machine id");
    }

    #[test]
    fn a_board_name_without_underscore_is_read() {
        assert_eq!(
            boot_identity("DAKEFPVH743 00480039 30345115 32373837"),
            Some(("DAKEFPVH743".into(), "004800393034511532373837".into()))
        );
        assert_eq!(boot_identity("CubeOrange_plus 003A0028 3132510D 39353232").map(|(n, _)| n), Some("CubeOrange_plus".into()));
    }

    #[test]
    fn other_banner_lines_are_not_a_board() {
        for line in ["ArduCopter V4.8.0-dev (113108bd)", "ChibiOS: 9aebaf4a", "RCOut: DS300:1-4 PWM:5-13", "IMU0: LSM6DSK320X fast sampling enabled 8.0kHz", "Frame: QUAD/X_REV", "PreArm: Battery 1 below minimum"] {
            assert_eq!(boot_identity(line), None, "{line}");
        }
    }
}

#[cfg(test)]
mod alt_target_tests {
    use super::*;
    use mavlink::dialects::ardupilotmega::{AUTOPILOT_VERSION_DATA, GLOBAL_POSITION_INT_DATA, NAV_CONTROLLER_OUTPUT_DATA};

    /// The altitude target the app shows at 20 m, when the vehicle reports this version and alt_error.
    fn target(frame: &str, version: Option<[u8; 4]>, alt_error: f32) -> Option<f64> {
        let mut st = LinkState::new();
        st.sample.frame = frame.into();
        let hdr = MavHeader { system_id: 1, component_id: st.target_component, sequence: 0 };
        handle_msg(&mut st, &hdr, MavMessage::GLOBAL_POSITION_INT(GLOBAL_POSITION_INT_DATA { relative_alt: 20_000, ..Default::default() }));
        handle_msg(&mut st, &hdr, MavMessage::NAV_CONTROLLER_OUTPUT(NAV_CONTROLLER_OUTPUT_DATA { alt_error, ..Default::default() }));
        if let Some(v) = version {
            let flight_sw_version = u32::from_be_bytes(v);
            handle_msg(&mut st, &hdr, MavMessage::AUTOPILOT_VERSION(AUTOPILOT_VERSION_DATA { flight_sw_version, ..Default::default() }));
        }
        apply_d_targets(&mut st);
        st.sample.alt_tar
    }

    const STABLE: u8 = 255;
    const BETA: u8 = 128;

    #[test]
    fn a_target_above_the_vehicle_is_above_it() {
        // 5 m below the target. Copter 4.7.0 to 4.7.3 say it with a minus.
        for v in [[4, 7, 0, BETA], [4, 7, 0, STABLE], [4, 7, 3, STABLE]] {
            assert_eq!(target("copter", Some(v), -5.0), Some(25.0), "{v:?}");
        }
        for v in [[4, 5, 7, STABLE], [4, 6, 3, STABLE], [4, 7, 4, BETA], [4, 7, 4, STABLE], [4, 8, 0, 0], [5, 7, 0, STABLE]] {
            assert_eq!(target("copter", Some(v), 5.0), Some(25.0), "{v:?}");
        }
        for v in [None, Some([4, 6, 3, STABLE]), Some([4, 7, 0, STABLE]), Some([4, 7, 3, STABLE]), Some([4, 8, 0, 0])] {
            assert_eq!(target("plane", v, 5.0), Some(25.0), "{v:?}");
        }
    }

    #[test]
    fn a_copter_of_unknown_version_shows_no_target() {
        assert_eq!(target("copter", None, 5.0), None);
    }
}

#[cfg(test)]
mod log_dir_tests {
    use super::*;

    #[test]
    fn sitl_logs_go_by_vehicle_type_apart_from_boards() {
        let mut st = LinkState::new();
        st.sample.boot_uid = "004B00393034511537393339".into();
        assert_eq!(log_dir_key(&st), "004B00393034511537393339");
        st.sample.params.insert("SIM_SPEEDUP".into(), 1.0);
        assert_eq!(log_dir_key(&st), "sitl");
        st.sample.frame = "plane".into();
        assert_eq!(log_dir_key(&st), "sitl-plane");
    }

    #[test]
    fn a_board_without_its_boot_line_is_its_system_id() {
        let st = LinkState::new();
        assert_eq!(log_dir_key(&st), "system-1");
    }
}

#[cfg(test)]
mod mission_shape_tests {
    use super::*;

    fn item(kind: &str, p1: f64, p2: f64) -> MissionItem {
        MissionItem { kind: kind.into(), lat: -35.36, lon: 149.16, alt: 60.0, p1, p2, ..Default::default() }
    }

    #[test]
    fn actions_carry_their_params_and_no_position() {
        let (cmd, frame, x, y, z, p) = mission_shape(&item("servo", 9.0, 1900.0));
        assert_eq!(cmd, MavCmd::MAV_CMD_DO_SET_SERVO);
        assert_eq!(frame, MavFrame::MAV_FRAME_MISSION);
        assert_eq!((x, y, z), (0, 0, 0.0));
        assert_eq!(p, [9.0, 1900.0, 0.0, 0.0]);
        let (cmd, _, _, _, _, p) = mission_shape(&item("speed", 0.0, 18.0));
        assert_eq!(cmd, MavCmd::MAV_CMD_DO_CHANGE_SPEED);
        assert_eq!(p, [0.0, 18.0, 0.0, 0.0]);
        let (cmd, _, _, _, _, p) = mission_shape(&item("jump", 5.0, 1.0));
        assert_eq!(cmd, MavCmd::MAV_CMD_DO_JUMP);
        assert_eq!(p, [5.0, 1.0, 0.0, 0.0]);
        assert_eq!(mission_shape(&item("distance", 250.0, 0.0)).0, MavCmd::MAV_CMD_CONDITION_DISTANCE);
    }

    #[test]
    fn loiter_points_keep_their_position_and_hold() {
        let (cmd, frame, x, y, z, p) = mission_shape(&item("loiter_time", 20.0, 0.0));
        assert_eq!(cmd, MavCmd::MAV_CMD_NAV_LOITER_TIME);
        assert_eq!(frame, MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT_INT);
        assert_eq!((x, y, z), (deg_e7(-35.36), deg_e7(149.16), 60.0));
        assert_eq!(p[0], 20.0);
        assert_eq!(mission_shape(&item("loiter_turns", 2.0, 0.0)).0, MavCmd::MAV_CMD_NAV_LOITER_TURNS);
        assert_eq!(mission_shape(&item("land", 0.0, 0.0)).0, MavCmd::MAV_CMD_NAV_LAND);
        assert_eq!(mission_shape(&item("roi", 0.0, 0.0)).0, MavCmd::MAV_CMD_DO_SET_ROI);
        let (cmd, frame, _, _, z, p) = mission_shape(&item("spline", 4.0, 0.0));
        assert_eq!((cmd, frame, p[0]), (MavCmd::MAV_CMD_NAV_SPLINE_WAYPOINT, MavFrame::MAV_FRAME_GLOBAL_RELATIVE_ALT_INT, 4.0));
        assert!(z > 0.0, "a spline keeps its altitude");
        assert_eq!(mission_shape(&item("waypoint", 3.0, 2.0)).5, [3.0, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn any_stored_command_uploads_with_its_values() {
        let mut photo = item("digicam_control", 0.0, 0.0);
        photo.x = 1.0;
        let (cmd, frame, x, _, _, _) = mission_shape(&photo);
        assert_eq!((cmd, frame, x), (MavCmd::MAV_CMD_DO_DIGICAM_CONTROL, MavFrame::MAV_FRAME_MISSION, 1));
        let mut terrain = item("waypoint", 0.0, 0.0);
        terrain.frame = Some("terrain".into());
        assert_eq!(mission_shape(&terrain).1, MavFrame::MAV_FRAME_GLOBAL_TERRAIN_ALT_INT);
        let mut gimbal = item("gimbal_pitchyaw", -45.0, 10.0);
        gimbal.z = 1.0;
        let (cmd, _, _, _, z, p) = mission_shape(&gimbal);
        assert_eq!((cmd, z, p[0], p[1]), (MavCmd::MAV_CMD_DO_GIMBAL_MANAGER_PITCHYAW, 1.0, -45.0, 10.0));
        assert_eq!(mission_shape(&item("vtol_takeoff", 0.0, 0.0)).0, MavCmd::MAV_CMD_NAV_VTOL_TAKEOFF);
        assert_eq!(mission_shape(&item("winch", 1.0, 1.0)).0, MavCmd::MAV_CMD_DO_WINCH);
    }
}

#[cfg(test)]
mod stream_watch_tests {
    use super::*;

    const RC: u32 = MSG_RC_CHANNELS as u32;

    fn rc_cmds(cmds: &[(f32, f32)]) -> usize {
        cmds.iter().filter(|(mid, _)| *mid == MSG_RC_CHANNELS).count()
    }

    #[test]
    fn a_flowing_message_is_not_asked_again() {
        let t0 = Instant::now();
        let mut w = StreamWatch::default();
        w.start(t0);
        for s in 0..20u64 {
            for &mid in WATCHED_STREAMS {
                w.seen(mid as u32, t0 + Duration::from_secs(s));
            }
            assert!(w.due(t0 + Duration::from_secs(s)).is_empty(), "second {s}");
        }
    }

    #[test]
    fn nothing_is_asked_during_the_grace_or_while_paused() {
        let t0 = Instant::now();
        let mut w = StreamWatch::default();
        assert!(w.due(t0 + Duration::from_secs(60)).is_empty(), "never started");
        w.start(t0);
        assert!(w.due(t0 + Duration::from_secs(4)).is_empty());
        w.pause();
        assert!(w.due(t0 + Duration::from_secs(60)).is_empty());
    }

    #[test]
    fn a_silent_message_is_asked_with_growing_gaps_and_a_cap() {
        let t0 = Instant::now();
        let mut w = StreamWatch::default();
        w.start(t0);
        let at = |s: u64| t0 + Duration::from_secs(s);
        // Everything else flows; only RC_CHANNELS never came.
        let mut asked = Vec::new();
        for s in 0..400u64 {
            for &mid in WATCHED_STREAMS {
                if mid != MSG_RC_CHANNELS {
                    w.seen(mid as u32, at(s));
                }
            }
            let due = w.due(at(s));
            assert_eq!(due.len(), rc_cmds(&due), "only RC is due");
            if rc_cmds(&due) > 0 {
                assert_eq!(due[0], (MSG_RC_CHANNELS, 40_000.0));
                asked.push(s);
            }
        }
        assert_eq!(asked, vec![5, 15, 45, 105, 165]);
    }

    #[test]
    fn a_message_that_stops_is_asked_again_and_the_count_restarts_when_it_returns() {
        let t0 = Instant::now();
        let mut w = StreamWatch::default();
        w.start(t0);
        let at = |s: u64| t0 + Duration::from_secs(s);
        for s in 0..=10 {
            w.seen(RC, at(s));
        }
        assert_eq!(rc_cmds(&w.due(at(12))), 0, "2 s quiet is under the limit");
        assert_eq!(rc_cmds(&w.due(at(13))), 1, "3 s quiet");
        assert_eq!(rc_cmds(&w.due(at(14))), 0, "waits for the next gap");
        w.seen(RC, at(15));
        assert_eq!(rc_cmds(&w.due(at(18))), 1, "back, then quiet again: a fresh first repeat");
    }

    #[test]
    fn a_new_set_restarts_the_count() {
        let t0 = Instant::now();
        let mut w = StreamWatch::default();
        w.start(t0);
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(rc_cmds(&w.due(at(5))), 1);
        w.start(at(6));
        assert_eq!(rc_cmds(&w.due(at(10))), 0, "grace after the new set");
        assert_eq!(rc_cmds(&w.due(at(11))), 1);
    }

    #[test]
    fn a_new_boot_on_an_open_link_is_flagged() {
        let mut st = LinkState::new();
        let hdr = MavHeader { system_id: 1, component_id: 1, sequence: 0 };
        let attitude = |ms: u32| MavMessage::ATTITUDE(mavlink::dialects::ardupilotmega::ATTITUDE_DATA {
            time_boot_ms: ms, roll: 0.0, pitch: 0.0, yaw: 0.0, rollspeed: 0.0, pitchspeed: 0.0, yawspeed: 0.0,
        });
        handle_msg(&mut st, &hdr, attitude(600_000));
        handle_msg(&mut st, &hdr, attitude(600_020));
        assert!(!st.new_boot);
        handle_msg(&mut st, &hdr, attitude(3_000));
        assert!(st.new_boot);
    }

    #[test]
    fn the_reboot_set_is_interval_commands_with_attitude_first() {
        let cmds = reboot_interval_cmds();
        assert_eq!(cmds[0], (MSG_ATTITUDE, 20_000.0));
        assert!(cmds.contains(&(MSG_RC_CHANNELS, 40_000.0)));
        assert!(cmds.contains(&(193.0, 500_000.0)));
    }

    #[test]
    fn the_queue_keeps_one_command_per_message() {
        let mut q = IntervalQueue::default();
        q.push((MSG_RC_CHANNELS, 40_000.0));
        q.push((MSG_RC_CHANNELS, 40_000.0));
        q.push((MSG_VFR_HUD, 100_000.0));
        assert_eq!(q.cmds.len(), 2);
    }

    #[test]
    fn a_parameter_float_is_its_shortest_decimal() {
        use super::param_f64;
        assert_eq!(param_f64(0.001), 0.001);
        assert_eq!(param_f64(1.001), 1.001);
        assert_eq!(param_f64(16_777_216.0), 16_777_216.0);
        // The same f32 goes back on a write.
        for v in [0.001_f32, 0.135, 2753028.0, -300.0, 1e-7] {
            assert_eq!(param_f64(v) as f32, v);
        }
    }
}

#[cfg(test)]
mod init_reboot {
    use super::init_reboot_names;
    use std::collections::HashMap;

    #[test]
    fn init_reboots_only_for_a_changed_boot_time_parameter() {
        let names: Vec<String> = ["BATT_MONITOR", "ATC_RAT_RLL_P", "SERIAL1_PROTOCOL"].iter().map(|s| s.to_string()).collect();
        let next = HashMap::from([("BATT_MONITOR".to_string(), 0.0), ("ATC_RAT_RLL_P".to_string(), 0.2), ("SERIAL1_PROTOCOL".to_string(), 2.0)]);
        let at_boot = |name: &str| name == "BATT_MONITOR" || name == "SERIAL1_PROTOCOL";
        let now = HashMap::from([("BATT_MONITOR".to_string(), 4.0), ("ATC_RAT_RLL_P".to_string(), 0.1), ("SERIAL1_PROTOCOL".to_string(), 2.0)]);
        assert_eq!(init_reboot_names(&names, &next, &now, false, at_boot), vec!["BATT_MONITOR".to_string()]);
        let same = HashMap::from([("BATT_MONITOR".to_string(), 0.0), ("SERIAL1_PROTOCOL".to_string(), 2.0)]);
        assert!(init_reboot_names(&names, &next, &same, true, at_boot).is_empty());
        // The whole set is read and the vehicle has no such parameter: nothing to wait for. A sailboat's airspeed
        // parameters, hidden while the sensor is off, are such a case.
        let hidden = HashMap::from([("BATT_MONITOR".to_string(), 0.0)]);
        assert!(init_reboot_names(&names, &next, &hidden, true, at_boot).is_empty());
        // Not read yet: counted as a change.
        assert_eq!(init_reboot_names(&names, &next, &HashMap::new(), false, at_boot), vec!["BATT_MONITOR".to_string(), "SERIAL1_PROTOCOL".to_string()]);
    }
}

#[cfg(test)]
mod restore {
    use super::*;
    use mavlink::dialects::ardupilotmega::{PARAM_VALUE_DATA, MavParamType};
    use mavlink::error::{MessageReadError, MessageWriteError};
    use std::collections::VecDeque;

    /// A vehicle that answers reads and writes by name, as ArduPilot does also for a group that is off, and says
    /// nothing about a name it does not have.
    struct Board {
        params: Mutex<HashMap<String, f32>>,
        out: Mutex<VecDeque<MavMessage>>,
        asked: Mutex<usize>,
    }

    impl MavConnection<MavMessage> for Board {
        fn recv(&self) -> Result<(MavHeader, MavMessage), MessageReadError> {
            match self.out.lock().unwrap().pop_front() {
                Some(msg) => Ok((MavHeader { system_id: 1, component_id: 1, sequence: 0 }, msg)),
                None => Err(MessageReadError::Io(std::io::ErrorKind::WouldBlock.into())),
            }
        }
        fn send(&self, _: &MavHeader, data: &MavMessage) -> Result<usize, MessageWriteError> {
            let name = match data {
                MavMessage::PARAM_REQUEST_READ(ask) => {
                    *self.asked.lock().unwrap() += 1;
                    param_name(&ask.param_id[..])
                }
                MavMessage::PARAM_SET(set) => {
                    let name = param_name(&set.param_id[..]);
                    if let Some(value) = self.params.lock().unwrap().get_mut(&name) {
                        *value = set.param_value;
                    }
                    name
                }
                _ => return Ok(0),
            };
            if let Some(value) = self.params.lock().unwrap().get(&name) {
                self.out.lock().unwrap().push_back(MavMessage::PARAM_VALUE(PARAM_VALUE_DATA {
                    param_id: param_id(&name),
                    param_value: *value,
                    param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
                    param_count: 2,
                    param_index: u16::MAX,
                }));
            }
            Ok(0)
        }
        fn recv_raw(&self) -> Result<mavlink::MAVLinkMessageRaw, MessageReadError> { unimplemented!() }
        fn try_recv(&self) -> Result<(MavHeader, MavMessage), MessageReadError> { self.recv() }
        fn send_raw(&self, _: &mavlink::MAVLinkMessageRaw) -> Result<usize, MessageWriteError> { unimplemented!() }
        fn set_protocol_version(&mut self, _: mavlink::MavlinkVersion) {}
        fn protocol_version(&self) -> mavlink::MavlinkVersion { mavlink::MavlinkVersion::V2 }
        fn set_allow_recv_any_version(&mut self, _: bool) {}
        fn allow_recv_any_version(&self) -> bool { true }
    }

    #[test]
    fn a_restore_reaches_the_parameters_of_a_group_that_is_off() {
        let on_board = [("Q_ENABLE", 0.0), ("ARSPD_TYPE", 0.0), ("Q_ANGLE_MAX", 3000.0), ("Q_RTL_ALT", 15.0), ("BATT2_MONITOR", 0.0)];
        let board = Board {
            params: Mutex::new(on_board.iter().map(|(name, value)| (name.to_string(), *value)).collect()),
            out: Mutex::default(),
            asked: Mutex::default(),
        };
        let mut st = LinkState::new();
        st.sample.ok = true;
        st.sample.armed = false;
        st.sample.heartbeat_at = wall_time();
        st.sample.frame = "plane".into();
        // The list the vehicle sent: the switches, and not what stands behind them.
        for name in ["Q_ENABLE", "BATT2_MONITOR"] {
            st.sample.params.insert(name.into(), 0.0);
        }
        st.sample.param_count = 2;
        st.sample.param_indices = [0, 1].into();
        let file: Vec<(String, f64)> = [("BATT2_MONITOR", 4.0), ("BATT2_VOLT_PIN", 18.0), ("Q_ANGLE_MAX", 2500.0), ("Q_ENABLE", 1.0), ("Q_RTL_ALT", 15.0), ("NOT_A_NAME", 1.0)]
            .map(|(name, value)| (name.to_string(), value)).into();
        let report = restore_params(&board, &mut st, &file, |_| {}).unwrap();
        assert_eq!((report.wrote, report.unchanged, report.missing, report.after_reboot, report.failed), (3, 1, 1, 1, 0));
        let now = board.params.lock().unwrap();
        assert_eq!((now["Q_ENABLE"], now["Q_ANGLE_MAX"], now["Q_RTL_ALT"], now["BATT2_MONITOR"]), (1.0, 2500.0, 15.0, 4.0));
        assert_eq!(*board.asked.lock().unwrap(), 4, "only the names the list lacks are asked for, once each");
    }
}
