//! A first hwdef for a board ArduPilot does not know, from the pins of its old firmware. A person finishes it.
use super::boards::Donors;
use super::dump::Dump;
use super::hw::Hw;
use std::fmt::Write;

pub struct Draft {
    pub hwdef: String,
    pub bootloader: String,
    pub open: Vec<String>,
    pub donors: Vec<String>,
}

/// The lines of a board definition that belong to the processor, not to the wiring.
fn chip_lines(lines: &[String]) -> Vec<String> {
    const KEYS: [&str; 9] = ["MCU", "FLASH_SIZE_KB", "FLASH_RESERVE_START_KB", "FLASH_BOOTLOADER_LOAD_KB", "FLASH_USE_MAX_KB", "STORAGE_FLASH_PAGE", "HAL_STORAGE_SIZE", "STM32_ST_USE_TIMER", "MCU_CLOCKRATE_MHZ"];
    let mut last = std::collections::BTreeMap::new();
    for l in lines {
        let l = l.split('#').next().unwrap_or("").trim();
        let word = l.strip_prefix("define ").unwrap_or(l).split_whitespace().next().unwrap_or("");
        if let Some(n) = KEYS.iter().position(|k| *k == word) {
            last.insert(n, l.to_string());
        }
    }
    last.into_values().collect()
}

/// The driver and the clock pair another board uses for the same gyro: `BMI270`, `1*MHZ 8*MHZ`.
fn gyro_lines(lines: &[String]) -> Option<(String, String)> {
    let words: Vec<Vec<&str>> = lines.iter().map(|l| l.split_whitespace().collect()).collect();
    let imu = words.iter().find(|w| w.len() > 2 && w[0] == "IMU" && w[2].starts_with("SPI:"))?;
    let device = &imu[2][4..];
    let spi = words.iter().find(|w| w.len() > 7 && w[0] == "SPIDEV" && w[1] == device)?;
    Some((imu[1].to_string(), format!("{} {} {}", spi[5], spi[6], spi[7])))
}

/// Betaflight's sensor alignment as an ArduPilot rotation. Betaflight's frame has Y left and Z up, ArduPilot's has Y right
/// and Z down, so an unrotated chip is ROLL_180. The Invensense driver swaps the chip's axes itself, which shifts its table.
/// Boards that both projects support under one name agree with both tables, apart from a few with another convention.
pub fn rotation(align: &str, driver: &str) -> Option<&'static str> {
    let swapped = driver == "Invensense";
    let align = align.to_ascii_uppercase().replace("_DEG", "").replace('_', "");
    Some(match (align.as_str(), swapped) {
        ("CW0" | "DEFAULT" | "", false) => "ROTATION_ROLL_180",
        ("CW90", false) => "ROTATION_ROLL_180_YAW_90",
        ("CW180", false) => "ROTATION_PITCH_180",
        ("CW270", false) => "ROTATION_ROLL_180_YAW_270",
        ("CW0FLIP", false) => "ROTATION_YAW_180",
        ("CW90FLIP", false) => "ROTATION_YAW_270",
        ("CW180FLIP", false) => "ROTATION_NONE",
        ("CW270FLIP", false) => "ROTATION_YAW_90",
        ("CW0" | "DEFAULT" | "", true) => "ROTATION_YAW_270",
        ("CW90", true) => "ROTATION_NONE",
        ("CW180", true) => "ROTATION_YAW_90",
        ("CW270", true) => "ROTATION_YAW_180",
        ("CW0FLIP", true) => "ROTATION_ROLL_180_YAW_270",
        ("CW90FLIP", true) => "ROTATION_ROLL_180",
        ("CW180FLIP", true) => "ROTATION_ROLL_180_YAW_90",
        ("CW270FLIP", true) => "ROTATION_PITCH_180",
        _ => return None,
    })
}

pub fn draft(d: &Dump, hw: &Hw, from: &Donors) -> Result<Draft, String> {
    if hw.outputs.is_empty() || hw.imus.is_empty() {
        return Err("The motor pins or the gyro of this board are not known, so there is nothing to draft from".into());
    }
    let name: String = hw.board.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let hse = d.num("system_hse_mhz").filter(|v| *v > 0.).unwrap_or(8.);
    let mut open = vec![
        format!("Board id: `AP_HW_{name}` has to be added to Tools/AP_Bootloader/board_types.txt with a free number."),
        "Gyro rotation: it is derived from the old alignment. The horizon has to follow the frame when it is tilted by hand, before any propeller goes on.".to_string(),
        "Battery scales: from the old settings; a multimeter confirms the voltage.".to_string(),
        "DMA: the build prints outputs and ports that share a DMA channel.".to_string(),
    ];
    if d.get("system_hse_mhz").is_none() {
        open.push("Crystal: 8 MHz is assumed. A wrong value stops USB from working.".into());
    }
    let mut o = format!("# hw definition file for processing by chibios_hwdef.py\n# DRAFT for {} made by ArduLoops from {} {}\n# processor lines from {}\n\nAPJ_BOARD_ID AP_HW_{name}\nOSCILLATOR_HZ {}\n{}\n", hw.board, d.firmware, d.version, from.base.board, (hse * 1e6) as u64, chip_lines(&from.base.lines).join("\n"));
    // USB and the debug port are the same pins on every one of these chips.
    let usb = "\n# USB\nPA11 OTG_FS_DM OTG1\nPA12 OTG_FS_DP OTG1\n";
    o.push_str(usb);
    if !["PA13", "PA14"].iter().any(|p| uses(hw, p)) {
        o.push_str("\n# debug\nPA13 JTMS-SWDIO SWD\nPA14 JTCK-SWCLK SWD\n");
    }
    for (bus, pins) in &hw.spi {
        let _ = writeln!(o, "\n# {bus}");
        for (role, pin) in ["SCK", "MISO", "MOSI"].iter().zip(pins.split('/')) {
            if pin != "-" {
                let _ = writeln!(o, "{pin} {bus}_{role} {bus}");
            }
        }
    }
    let mut cs = String::new();
    let mut dev = String::new();
    let mut sensors = String::new();
    for (n, imu) in hw.imus.iter().enumerate() {
        let n = n + 1;
        let _ = writeln!(cs, "{} GYRO{n}_CS CS", imu.cs);
        let Some((drv, clock)) = from.gyros.get(&imu.chip).and_then(|g| gyro_lines(&g.lines)) else {
            open.push(format!("Gyro {n}: {}, so its SPIDEV and IMU lines are missing.", if imu.chip.is_empty() { "the old firmware did not name the chip".into() } else { format!("no ArduPilot board has a {} to copy from", imu.chip) }));
            continue;
        };
        let turn = rotation(&imu.rotation, &drv).unwrap_or_else(|| {
            open.push(format!("Gyro {n}: alignment `{}` has no fixed rotation here.", imu.rotation));
            "ROTATION_NONE"
        });
        if drv == "Invensensev2" {
            open.push(format!("Gyro {n}: the {drv} driver turns the chip's axes itself, so its rotation line needs a check first of all."));
        }
        let _ = writeln!(dev, "SPIDEV imu{n} {} DEVID1 GYRO{n}_CS {clock}", imu.bus);
        let _ = writeln!(sensors, "IMU {drv} SPI:imu{n} {turn}");
    }
    let bus_of = |key: &str| d.num(key).filter(|v| *v > 0.).map(|v| format!("SPI{v}"));
    let mut extra = String::new();
    for (key, label, bus, line, defs) in [
        ("osd", "OSD1_CS", bus_of("max7456_spi_bus"), "SPIDEV osd {bus} DEVID4 OSD1_CS MODE0 10*MHZ 10*MHZ", "define OSD_ENABLED 1\ndefine HAL_OSD_TYPE_DEFAULT 1\nROMFS_WILDCARD libraries/AP_OSD/fonts/font*.bin\n"),
        ("sdcard", "SDCARD_CS", bus_of("sdcard_spi_bus"), "SPIDEV sdcard {bus} DEVID2 SDCARD_CS MODE0 400*KHZ 25*MHZ", "define HAL_OS_FATFS_IO 1\n"),
        ("flash", "FLASH1_CS", bus_of("flash_spi_bus"), "SPIDEV dataflash {bus} DEVID3 FLASH1_CS MODE3 32*MHZ 32*MHZ", "define HAL_LOGGING_DATAFLASH_ENABLED 1\n"),
    ] {
        let Some(pin) = hw.pins.get(key) else { continue };
        let _ = writeln!(cs, "{pin} {label} CS");
        match bus {
            Some(b) => {
                let _ = writeln!(dev, "{}", line.replace("{bus}", &b));
                extra.push_str(defs);
            }
            None => open.push(format!("{key}: its SPI bus is not in the dump, so it has only its select pin.")),
        }
    }
    let _ = write!(o, "\n# select pins\n{cs}\n# SPI devices\n{dev}");
    if !hw.i2c.is_empty() {
        let _ = writeln!(o, "\n# I2C\nI2C_ORDER {}", hw.i2c.keys().cloned().collect::<Vec<_>>().join(" "));
        for (bus, pins) in &hw.i2c {
            for (role, pin) in ["SCL", "SDA"].iter().zip(pins.split('/')) {
                if pin != "-" {
                    let _ = writeln!(o, "{pin} {bus}_{role} {bus}");
                }
            }
        }
    }
    let uart = |n: &str| match n {
        "1" | "2" | "3" | "6" => format!("USART{n}"),
        _ => format!("UART{n}"),
    };
    let ports: Vec<(String, &String)> = hw.uarts.iter().map(|(k, v)| (uart(k.trim_start_matches("UART")), v)).collect();
    let _ = writeln!(o, "\n# serial ports\nSERIAL_ORDER OTG1 {}", ports.iter().map(|p| p.0.clone()).collect::<Vec<_>>().join(" "));
    for (name, pins) in &ports {
        for (role, pin) in ["TX", "RX"].iter().zip(pins.split('/')) {
            if pin != "-" {
                let _ = writeln!(o, "{pin} {name}_{role} {name}");
            }
        }
    }
    o.push_str("\n# motors and servos\n");
    let mut n = 0;
    for pin in &hw.outputs {
        match d.timers.get(pin) {
            Some(t) => {
                n += 1;
                let _ = writeln!(o, "{pin} {t} {} PWM({n}) GPIO({})", t.split('_').next().unwrap_or(""), 49 + n);
            }
            None => open.push(format!("Output on {pin}: its timer is not in the dump, so the line is missing.")),
        }
    }
    o.push_str("\n# battery\n");
    for (key, label) in [("vbat", "BATT_VOLTAGE_SENS"), ("current", "BATT_CURRENT_SENS"), ("rssi", "RSSI_ADC")] {
        if let Some(pin) = hw.pins.get(key) {
            let _ = writeln!(o, "{pin} {label} ADC1 SCALE(1)");
        }
    }
    let volt = d.num("vbat_scale").map(|s| if d.firmware == "inav" { s / 100. } else { s / d.num("vbat_divider").unwrap_or(10.).max(1.) / d.num("vbat_multiplier").unwrap_or(1.).max(1.) });
    let amp = d.num("ibata_scale").or(d.num("current_meter_scale")).filter(|s| *s > 0.).map(|s| 10_000. / s);
    if let (Some(pin), Some(volt)) = (hw.pins.get("vbat").and_then(|p| adc_channel(p)), volt) {
        let _ = writeln!(o, "define HAL_BATT_MONITOR_DEFAULT 4\ndefine HAL_BATT_VOLT_PIN {pin}\ndefine HAL_BATT_VOLT_SCALE {volt:.1}");
        if let (Some(pin), Some(amp)) = (hw.pins.get("current").and_then(|p| adc_channel(p)), amp) {
            let _ = writeln!(o, "define HAL_BATT_CURR_PIN {pin}\ndefine HAL_BATT_CURR_SCALE {amp:.1}");
        }
    }
    if let Some(pin) = hw.pins.get("beeper") {
        let _ = writeln!(o, "\n# beeper\n{pin} BUZZER OUTPUT GPIO(80) LOW\ndefine HAL_BUZZER_PIN 80");
    }
    if let Some(pin) = d.resources.get("LED 1") {
        let _ = writeln!(o, "\n# LED\n{pin} LED0 OUTPUT LOW GPIO(90)\ndefine AP_NOTIFY_GPIO_LED_1_ENABLED 1\ndefine AP_NOTIFY_GPIO_LED_1_PIN 90");
    }
    for (n, (name, pin)) in hw.switches.iter().enumerate() {
        let _ = writeln!(o, "\n# switched output\n{pin} {name} OUTPUT GPIO({}) LOW", 81 + n);
        open.push(format!("{name} on {pin} switches something on the board. LOW at start is a guess: it can cut the power of a video transmitter or a receiver."));
    }
    let _ = write!(o, "\n# sensors\n{sensors}");
    for b in &hw.baros {
        let _ = writeln!(o, "BARO {} I2C:0:0x76", if b.starts_with("SPL06") { "SPL06" } else { b });
        open.push(format!("Barometer {b}: address 0x76 on the first I2C bus is assumed."));
    }
    let _ = write!(o, "define AP_COMPASS_PROBING_ENABLED 1\n\n{extra}\n# motors stay on the pads they had\ndefine HAL_FRAME_TYPE_DEFAULT 12\n");

    let mut b = format!("# hw definition file for the bootloader\n# DRAFT for {}\n\nAPJ_BOARD_ID AP_HW_{name}\nOSCILLATOR_HZ {}\n{}\n\nSERIAL_ORDER OTG1\n{}\n", hw.board, (hse * 1e6) as u64, chip_lines(&from.bootloader).join("\n"), &usb[1..]);
    if let Some(pin) = d.resources.get("LED 1") {
        let _ = writeln!(b, "{pin} LED_BOOTLOADER OUTPUT LOW\ndefine HAL_LED_ON 0");
    }
    let _ = write!(b, "\n# select pins stay high in the bootloader\n{cs}");
    let mut donors = vec![from.base.board.clone()];
    donors.extend(from.gyros.iter().map(|(chip, g)| format!("{} ({chip})", g.board)));
    Ok(Draft { hwdef: o, bootloader: b, open, donors })
}

fn uses(hw: &Hw, pin: &str) -> bool {
    hw.outputs.iter().any(|p| p == pin) || hw.pins.values().any(|p| p == pin) || hw.switches.values().any(|p| p == pin) || hw.imus.iter().any(|i| i.cs == pin)
        || hw.uarts.values().chain(hw.spi.values()).chain(hw.i2c.values()).any(|p| p.split('/').any(|x| x == pin))
}

/// ADC1 channel of a pin: the same on STM32F4 and F7. H7 numbers them differently.
fn adc_channel(pin: &str) -> Option<u32> {
    let n: u32 = pin.get(2..)?.parse().ok()?;
    match pin.get(..2)? {
        "PA" if n < 8 => Some(n),
        "PB" if n < 2 => Some(8 + n),
        "PC" if n < 6 => Some(10 + n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{dump, hw};
    use super::*;
    use crate::fc::boards::Donor;

    fn donors() -> Donors {
        let lines = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        let main = "MCU STM32F4xx STM32F405xx\nFLASH_SIZE_KB 1024\ndefine HAL_STORAGE_SIZE 15360\nSTORAGE_FLASH_PAGE 1\nFLASH_RESERVE_START_KB 48\nSPIDEV bmi270 SPI1 DEVID1 BMI270_CS MODE3 1*MHZ 10*MHZ\nIMU BMI270 SPI:bmi270 ROTATION_YAW_90";
        let donor = || Donor { board: "other".into(), lines: lines(main) };
        Donors { base: donor(), bootloader: lines("MCU STM32F4xx STM32F405xx\nFLASH_SIZE_KB 1024\nFLASH_RESERVE_START_KB 0\nFLASH_BOOTLOADER_LOAD_KB 48"), gyros: [("BMI270".to_string(), donor())].into() }
    }

    #[test]
    fn a_draft_reads_back_as_the_same_wiring() {
        let mut d = dump::parse(dump::tests::BF);
        d.gyro = Some("BMI270".into());
        d.baro = Some("DPS310".into());
        let yours = hw::from_dump(&d);
        let f = draft(&d, &yours, &donors()).unwrap();
        let text = f.hwdef.clone();
        let lines = hw::expand("X/hwdef.dat", &|_| Some(text.clone()), 0);
        let back = hw::from_hwdef("SPEEDYBEEF405V3", lines, &Default::default());
        let m = hw::compare(&yours, &back, 4);
        assert_eq!(m.verdict, "same_wiring", "{:?}\n{}", m.differences, f.hwdef);
        assert_eq!(back.imus[0].rotation, "ROTATION_ROLL_180");
        assert!(f.hwdef.contains("HAL_BATT_VOLT_PIN 10") && f.hwdef.contains("SPIDEV sdcard SPI2"));
        assert!(f.open.iter().any(|o| o.contains("PINIO1")));
        assert!(f.bootloader.contains("FLASH_BOOTLOADER_LOAD_KB 48"));
    }

    #[test]
    fn rotations_of_boards_both_projects_support() {
        assert_eq!(rotation("CW0", "BMI270"), Some("ROTATION_ROLL_180"));
        assert_eq!(rotation("CW90_DEG_FLIP", "Invensensev3"), Some("ROTATION_YAW_270"));
        assert_eq!(rotation("CW270", "Invensense"), Some("ROTATION_YAW_180"));
        assert_eq!(rotation("CUSTOM", "BMI270"), None);
    }

    #[test]
    fn a_gyro_nobody_has_stays_open() {
        let d = dump::parse(dump::tests::BF);
        let mut hw = hw::from_dump(&d);
        hw.imus[0].chip = "NEW123".into();
        let f = draft(&d, &hw, &donors()).unwrap();
        assert!(f.open.iter().any(|o| o.contains("NEW123")) && !f.hwdef.contains("\nIMU "));
    }
}
