---
name: legacy
when: A parameter, a unit, a value, a default or a behavior from a doc page, a forum post, an older parameter file or memory that this firmware no longer has or does differently: parameters renamed, rescaled or inverted in later releases, and changes that make advice for an older release wrong.
tools:
---
# Changes between releases

## Facts

- After an update, the firmware copies the value of an old parameter into its new name on the first boot, scaled as the table below says. The old name is then gone. A doc page, a forum post or a parameter file written for an older release still uses the old name and the old unit.
- `param_doc` gives the name, the unit and the range on the firmware it names. An old name is `known: false` there, or has `renamed_to` when the release keeps it to carry an old value over.
- A value from a source that used an old name is in the old unit. On the new name it is the old value times the factor in the table: `ATC_ACCEL_R_MAX` 110000 (cdeg/s²) is `ATC_ACC_R_MAX` 1100 (deg/s²).
- `ARMING_CHECK` became `ARMING_SKIPCHK` in 4.7, and the meaning is inverted. `ARMING_CHECK` is a mask of checks to run (1 is all, 0 is none). `ARMING_SKIPCHK` is a mask of checks to skip (0 skips none, -1 skips all). A check keeps its bit number: bit 3 is GPS lock in both. Converted in `libraries/AP_Arming/AP_Arming.cpp`, `AP_Arming::init`.
- The per-receiver GPS parameters took the receiver number in 4.6: `GPS_TYPE` and `GPS_TYPE2` became `GPS1_TYPE` and `GPS2_TYPE`, and the other per-receiver names moved the same way, such as `GPS_GNSS_MODE` to `GPS1_GNSS_MODE` and `GPS_RATE_MS` to `GPS1_RATE_MS`, with the same values. Converted in `libraries/AP_GPS/AP_GPS.cpp`.
- On Rover the default of `WP_PIVOT_ANGLE` is 0 from 4.7: no pivot turns. Up to 4.6 it was 60, so a page or a parameter file from then expects a skid-steered rover to stop and turn on the spot at a corner without setting it. (libraries/AR_WPNav/AR_PivotTurn.cpp)
- A parameter that is in neither list and is `known: false` was renamed, removed, or belongs to a feature not built into that firmware; `source_browser` on the release shows which.

## Renamed in code

| Old name | Name now | Value | Since | Converted in |
|---|---|---|---|---|
| ARMING_CHECK | ARMING_SKIPCHK | inverted: ARMING_CHECK is the checks to run (1 all), ARMING_SKIPCHK the checks to skip (0 none, -1 all), same bit numbers | 4.7 | libraries/AP_Arming/AP_Arming.cpp |
| GPS_TYPE | GPS1_TYPE | same value | 4.6 | libraries/AP_GPS/AP_GPS.cpp |
| GPS_TYPE2 | GPS2_TYPE | same value | 4.6 | libraries/AP_GPS/AP_GPS.cpp |
| LIM_ROLL_CD | ROLL_LIMIT_DEG | ×0.01, cdeg to deg | Plane 4.5 | ArduPlane/Parameters.cpp |
| LIM_PITCH_MAX | PTCH_LIM_MAX_DEG | ×0.01, cdeg to deg | Plane 4.5 | ArduPlane/Parameters.cpp |
| LIM_PITCH_MIN | PTCH_LIM_MIN_DEG | ×0.01, cdeg to deg | Plane 4.5 | ArduPlane/Parameters.cpp |
| TRIM_PITCH_CD | PTCH_TRIM_DEG | ×0.01, cdeg to deg | Plane 4.5 | ArduPlane/Parameters.cpp |
| TRIM_ARSPD_CM | AIRSPEED_CRUISE | ×0.01, cm/s to m/s | Plane 4.5 | ArduPlane/Parameters.cpp |
| MIN_GNDSPD_CM | MIN_GROUNDSPEED | ×0.01, cm/s to m/s | Plane 4.5 | ArduPlane/Parameters.cpp |
| ALT_HOLD_RTL | RTL_ALTITUDE | ×0.01, cm to m | Plane 4.5 | ArduPlane/Parameters.cpp |
| ALT_HOLD_FBWCM | CRUISE_ALT_FLOOR | ×0.01, cm to m | Plane 4.5 | ArduPlane/Parameters.cpp |
| LAND_PITCH_CD | LAND_PITCH_DEG | ×0.01, cdeg to deg | Plane 4.5 | libraries/AP_Landing/AP_Landing.cpp |
| ARSPD_FBW_MIN | AIRSPEED_MIN | same value | Plane 4.2 | ArduPlane/Parameters.cpp |
| ARSPD_FBW_MAX | AIRSPEED_MAX | same value | Plane 4.2 | ArduPlane/Parameters.cpp |
| Q_YAW_RATE_MAX | Q_PLT_Y_RATE | same value | Plane 4.3 | ArduPlane/quadplane.cpp |
| ARSPD_TUBE_ORDER | ARSPD_TUBE_ORDR | same value | 4.4 | libraries/AP_Airspeed/AP_Airspeed.cpp |
| RNGFNDn_MIN_CM | RNGFNDn_MIN | ×0.01, cm to m | 4.7 | libraries/AP_RangeFinder/AP_RangeFinder_Params.cpp |
| RNGFNDn_MAX_CM | RNGFNDn_MAX | ×0.01, cm to m | 4.7 | libraries/AP_RangeFinder/AP_RangeFinder_Params.cpp |
| RNGFNDn_GNDCLEAR | RNGFNDn_GNDCLR | ×0.01, cm to m | 4.7 | libraries/AP_RangeFinder/AP_RangeFinder_Params.cpp |
| PSC_POSZ_P | PSC_D_POS_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_POSXY_P | PSC_NE_POS_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_POSZ_P | Q_P_D_POS_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_POSXY_P | Q_P_NE_POS_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| FS_SHORT_TIMEOUT | none: removed | the short RC failsafe action starts as soon as RC failsafe is detected; FS_LONG_TIMEOUT still sets the long one | Plane 4.7 | ArduPlane/events.cpp |

## Renamed in the conversion tables

Each row is one entry of a `ConversionInfo` table in the source, at the ArduPilot commit `scripts/check-upstream.mjs` pins. "Since" is the release its conversion names.

| Old name | Name now | Value | Since | Converted in |
|---|---|---|---|---|
| ORIGIN_ALT | AHRS_ORIGIN_ALT | same value | 4.7 | ArduSub/Parameters.cpp |
| ORIGIN_LAT | AHRS_ORIGIN_LAT | same value | 4.7 | ArduSub/Parameters.cpp |
| ORIGIN_LON | AHRS_ORIGIN_LON | same value | 4.7 | ArduSub/Parameters.cpp |
| ATC_ACCEL_P_MAX | ATC_ACC_P_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| ATC_ACCEL_R_MAX | ATC_ACC_R_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| ATC_ACCEL_Y_MAX | ATC_ACC_Y_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| ANGLE_MAX | ATC_ANGLE_MAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| ATC_SLEW_YAW | ATC_RATE_WPY_MAX | old × 0.01, deg/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| AVOID_ANGLE_MAX | AVOID_ANG_MAX | old × 0.01 | 4.7 | libraries/AC_Avoidance/AC_Avoid.cpp |
| CIRCLE_RADIUS | CIRCLE_RADIUS_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Circle.cpp |
| LAND_ALT_LOW | LAND_ALT_LOW_M | old × 0.01 | 4.7 | ArduCopter/mode_land.cpp |
| LAND_SPEED_HIGH | LAND_SPD_HIGH_MS | old × 0.01 | 4.7 | ArduCopter/mode_land.cpp |
| LAND_SPEED | LAND_SPD_MS | old × 0.01 | 4.7 | ArduCopter/mode_land.cpp |
| LOIT_ACC_MAX | LOIT_ACC_MAX_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| LOIT_BRK_ACCEL | LOIT_BRK_ACC_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| LOIT_BRK_JERK | LOIT_BRK_JRK_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| LOIT_SPEED | LOIT_SPEED_MS | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| PHLD_BRAKE_ANGLE | PHLD_BRK_ANGLE | old × 0.01 | 4.7 | ArduCopter/mode_poshold.cpp |
| PILOT_ACCEL_Z | PILOT_ACC_Z | old × 0.01 | 4.7 | ArduCopter/Parameters.cpp |
| PILOT_SPEED_DN | PILOT_SPD_DN | old × 0.01 | 4.7 | ArduCopter/Parameters.cpp |
| PILOT_SPEED_UP | PILOT_SPD_UP | old × 0.01 | 4.7 | ArduCopter/Parameters.cpp |
| PILOT_TKOFF_ALT | PILOT_TKO_ALT_M | old × 0.01 | 4.7 | ArduCopter/Parameters.cpp |
| PSC_ACCZ_D | PSC_D_ACC_D | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_D_FF | PSC_D_ACC_D_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_FF | PSC_D_ACC_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_FLTD | PSC_D_ACC_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_FLTE | PSC_D_ACC_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_FLTT | PSC_D_ACC_FLTT | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_I | PSC_D_ACC_I | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_IMAX | PSC_D_ACC_IMAX | old × 0.001 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_NEF | PSC_D_ACC_NEF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_NTF | PSC_D_ACC_NTF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_P | PSC_D_ACC_P | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_PDMX | PSC_D_ACC_PDMX | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_ACCZ_SMAX | PSC_D_ACC_SMAX | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_D | PSC_D_VEL_D | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_FF | PSC_D_VEL_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_FLTD | PSC_D_VEL_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_FLTE | PSC_D_VEL_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_I | PSC_D_VEL_I | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_IMAX | PSC_D_VEL_IMAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELZ_P | PSC_D_VEL_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_D | PSC_NE_VEL_D | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_FF | PSC_NE_VEL_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_FLTD | PSC_NE_VEL_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_FLTE | PSC_NE_VEL_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_I | PSC_NE_VEL_I | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_IMAX | PSC_NE_VEL_IMAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| PSC_VELXY_P | PSC_NE_VEL_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_A_ACCEL_P_MAX | Q_A_ACC_P_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| Q_A_ACCEL_R_MAX | Q_A_ACC_R_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| Q_A_ACCEL_Y_MAX | Q_A_ACC_Y_MAX | old × 0.01, deg/s/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| Q_ANGLE_MAX | Q_A_ANGLE_MAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| Q_A_SLEW_YAW | Q_A_RATE_WPY_MAX | old × 0.01, deg/s | 4.7 | libraries/AC_AttitudeControl/AC_AttitudeControl.cpp |
| Q_LOIT_ACC_MAX | Q_LOIT_ACC_MAX_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| Q_LOIT_BRK_ACCEL | Q_LOIT_BRK_ACC_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| Q_LOIT_BRK_JERK | Q_LOIT_BRK_JRK_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| Q_LOIT_SPEED | Q_LOIT_SPEED_MS | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_Loiter.cpp |
| Q_P_ACCZ_D | Q_P_D_ACC_D | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_D_FF | Q_P_D_ACC_D_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_FF | Q_P_D_ACC_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_FLTD | Q_P_D_ACC_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_FLTE | Q_P_D_ACC_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_FLTT | Q_P_D_ACC_FLTT | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_I | Q_P_D_ACC_I | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_IMAX | Q_P_D_ACC_IMAX | old × 0.001 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_NEF | Q_P_D_ACC_NEF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_NTF | Q_P_D_ACC_NTF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_P | Q_P_D_ACC_P | old × 0.1 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_PDMX | Q_P_D_ACC_PDMX | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_ACCZ_SMAX | Q_P_D_ACC_SMAX | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_D | Q_P_D_VEL_D | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_FF | Q_P_D_VEL_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_FLTD | Q_P_D_VEL_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_FLTE | Q_P_D_VEL_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_I | Q_P_D_VEL_I | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_IMAX | Q_P_D_VEL_IMAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELZ_P | Q_P_D_VEL_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_D | Q_P_NE_VEL_D | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_FF | Q_P_NE_VEL_FF | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_FLTD | Q_P_NE_VEL_FLTD | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_FLTE | Q_P_NE_VEL_FLTE | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_I | Q_P_NE_VEL_I | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_IMAX | Q_P_NE_VEL_IMAX | old × 0.01 | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_P_VELXY_P | Q_P_NE_VEL_P | same value | 4.7 | libraries/AC_AttitudeControl/AC_PosControl.cpp |
| Q_WP_ACCEL | Q_WP_ACC | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_ACCEL_C | Q_WP_ACC_CNR | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_ACCEL_Z | Q_WP_ACC_Z | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_RADIUS | Q_WP_RADIUS_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_SPEED | Q_WP_SPD | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_SPEED_DN | Q_WP_SPD_DN | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| Q_WP_SPEED_UP | Q_WP_SPD_UP | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| RTL_ALT_FINAL | RTL_ALT_FINAL_M | old × 0.01 | 4.7 | ArduCopter/mode_rtl.cpp |
| RTL_ALT | RTL_ALT_M | old × 0.01 | 4.7 | ArduCopter/mode_rtl.cpp |
| RTL_CLIMB_MIN | RTL_CLIMB_MIN_M | old × 0.01 | 4.7 | ArduCopter/mode_rtl.cpp |
| RTL_SPEED | RTL_SPEED_MS | old × 0.01 | 4.7 | ArduCopter/mode_rtl.cpp |
| WPNAV_ACCEL | WP_ACC | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_ACCEL_C | WP_ACC_CNR | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_ACCEL_Z | WP_ACC_Z | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_RADIUS | WP_RADIUS_M | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_SPEED | WP_SPD | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_SPEED_DN | WP_SPD_DN | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
| WPNAV_SPEED_UP | WP_SPD_UP | old × 0.01 | 4.7 | libraries/AC_WPNav/AC_WPNav.cpp |
