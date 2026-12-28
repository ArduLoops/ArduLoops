//! The STM32 ROM bootloader over USB (DfuSe): read, erase, write and check the whole flash.
use std::time::Duration;

const VID: u16 = 0x0483;
const PID: u16 = 0xdf11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sector {
    pub address: u32,
    pub size: u32,
    pub readable: bool,
    pub writable: bool,
}

/// `@Internal Flash  /0x08000000/04*016Kg,01*064Kg,07*128Kg` to its sectors.
pub fn layout(text: &str) -> Result<Vec<Sector>, String> {
    let bad = || format!("Unreadable flash layout `{text}`");
    let mut out = Vec::new();
    let mut parts = text.split('/').skip(1);
    while let (Some(at), Some(list)) = (parts.next(), parts.next()) {
        let mut address = u32::from_str_radix(at.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).map_err(|_| bad())?;
        for item in list.split(',') {
            let (count, rest) = item.trim().split_once('*').ok_or_else(bad)?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let mut tail = rest[digits.len()..].chars();
            let (count, size): (u32, u32) = (count.trim().parse().map_err(|_| bad())?, digits.parse().map_err(|_| bad())?);
            let unit = match tail.next() {
                Some('K') => 1024,
                Some('M') => 1024 * 1024,
                Some(' ') | Some('B') => 1,
                _ => return Err(bad()),
            };
            // Bits of the type letter: 1 readable, 2 erasable, 4 writable.
            let kind = tail.next().map(|c| c as u32 & 7).unwrap_or(7);
            for _ in 0..count.min(4096) {
                out.push(Sector { address, size: size * unit, readable: kind & 1 != 0, writable: kind & 6 == 6 });
                address = address.checked_add(size * unit).ok_or_else(bad)?;
            }
        }
    }
    if out.is_empty() { Err(bad()) } else { Ok(out) }
}

/// The parts of the bootloader the upload uses; the tests stand in for the chip.
pub trait Chip {
    fn block(&self) -> usize;
    fn erase(&mut self, address: u32) -> Result<(), String>;
    fn write(&mut self, address: u32, data: &[u8]) -> Result<(), String>;
    fn read(&mut self, address: u32, len: usize, progress: &mut dyn FnMut(usize)) -> Result<Vec<u8>, String>;
}

/// Erases every sector, writes `image` from the first one and reads it back.
/// The whole flash is erased so that nothing of the old firmware is taken for ArduPilot's stored parameters.
pub fn program(chip: &mut dyn Chip, sectors: &[Sector], image: &[u8], progress: &mut dyn FnMut(&str, usize, usize)) -> Result<(), String> {
    let start = sectors.first().ok_or("No flash sectors")?.address;
    for (n, s) in sectors.iter().enumerate() {
        progress("erasing", n, sectors.len());
        chip.erase(s.address)?;
    }
    let block = chip.block();
    let mut done = 0;
    for part in image.chunks(block) {
        // Erased flash already reads 0xff.
        if part.iter().any(|b| *b != 0xff) {
            chip.write(start + done as u32, part)?;
        }
        done += part.len();
        progress("writing", done, image.len());
    }
    progress("verifying", 0, image.len());
    let total = image.len();
    let back = chip.read(start, total, &mut |n| progress("verifying", n, total))?;
    match back.iter().zip(image).position(|(a, b)| a != b) {
        None if back.len() == image.len() => Ok(()),
        None => Err("Verification read less than was written".into()),
        Some(at) => Err(format!("Verification failed at 0x{:08x}", start as usize + at)),
    }
}

/// The serial number the ROM bootloader shows is computed from the chip's 96-bit id.
pub fn serial_of(uid: &str) -> Option<String> {
    if uid.len() != 24 {
        return None;
    }
    // The id is three words, printed as numbers; the bytes in memory are little-endian.
    let mut id = Vec::new();
    for w in 0..3 {
        id.extend_from_slice(&u32::from_str_radix(uid.get(w * 8..w * 8 + 8)?, 16).ok()?.to_le_bytes());
    }
    Some(format!("{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}", id[11], id[10].wrapping_add(id[2]), id[9], id[8].wrapping_add(id[0]), id[7], id[6]))
}

#[cfg(target_os = "android")]
pub fn present() -> Result<Vec<serde_json::Value>, String> {
    Err("DFU needs a computer".into())
}

#[cfg(not(target_os = "android"))]
pub use native::*;

#[cfg(not(target_os = "android"))]
mod native {
    use super::*;
    use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient};
    use nusb::MaybeFuture;
    use serde_json::{json, Value};

    const DNLOAD: u8 = 1;
    const UPLOAD: u8 = 2;
    const GETSTATUS: u8 = 3;
    const CLRSTATUS: u8 = 4;
    const ABORT: u8 = 6;
    const STATE_IDLE: u8 = 2;
    const STATE_BUSY: u8 = 4;
    const STATE_DNLOAD_IDLE: u8 = 5;
    const STATE_MANIFEST: u8 = 7;
    const STATE_ERROR: u8 = 10;
    const WAIT: Duration = Duration::from_secs(5);

    fn found() -> Result<Vec<nusb::DeviceInfo>, String> {
        Ok(nusb::list_devices().wait().map_err(|e| format!("USB devices could not be listed: {e}"))?.filter(|d| d.vendor_id() == VID && d.product_id() == PID).collect())
    }

    /// Boards that wait in the ROM bootloader.
    pub fn present() -> Result<Vec<Value>, String> {
        Ok(found()?
            .iter()
            .map(|d| {
                #[cfg(windows)]
                let driver = d.driver().map(str::to_string);
                #[cfg(not(windows))]
                let driver: Option<String> = None;
                #[cfg(windows)]
                let ready = driver.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("winusb"));
                #[cfg(not(windows))]
                let ready = true;
                json!({ "serial": d.serial_number(), "driver": driver, "driver_ready": ready })
            })
            .collect())
    }

    pub struct Dfu {
        interface: nusb::Interface,
        block: usize,
        pub sectors: Vec<Sector>,
        pub serial: String,
    }

    impl Dfu {
        /// Opens the only board in DFU. Two at once is an error: nothing tells them apart here.
        pub fn open() -> Result<Self, String> {
            let list = found()?;
            let info = match list.as_slice() {
                [] => return Err("No board in DFU mode was found".into()),
                [one] => one,
                _ => return Err("More than one board is in DFU mode; leave only one connected".into()),
            };
            let device = info.open().wait().map_err(|e| {
                if cfg!(windows) {
                    format!("The DFU device could not be opened ({e}). Windows needs the WinUSB driver for `STM32 BOOTLOADER`; Zadig (zadig.akeo.ie) installs it")
                } else if cfg!(target_os = "linux") {
                    format!("The DFU device could not be opened ({e}). Linux needs a udev rule for USB id 0483:df11")
                } else {
                    format!("The DFU device could not be opened: {e}")
                }
            })?;
            let interface = device.claim_interface(0).wait().map_err(|e| format!("The DFU interface is in use: {e}"))?;
            let mut internal = None;
            let mut block = 2048;
            for alt in interface.descriptors() {
                for d in alt.descriptors() {
                    // The DFU functional descriptor holds the transfer size at bytes 5 and 6.
                    if d.descriptor_type() == 0x21 && d.len() >= 7 {
                        block = u16::from_le_bytes([d[5], d[6]]) as usize;
                    }
                }
                let Some(index) = alt.string_index() else { continue };
                let name = device.get_string_descriptor(index, 0x0409, WAIT).wait().unwrap_or_default();
                if name.starts_with("@Internal Flash") && internal.is_none() {
                    internal = Some((alt.alternate_setting(), layout(&name)?));
                }
            }
            let (alt, sectors) = internal.ok_or("The DFU device shows no internal flash")?;
            if interface.get_alt_setting() != alt {
                interface.set_alt_setting(alt).wait().map_err(|e| e.to_string())?;
            }
            if !(64..=8192).contains(&block) {
                return Err(format!("Unexpected DFU transfer size {block}"));
            }
            let mut dfu = Self { interface, block, sectors, serial: info.serial_number().unwrap_or("").to_string() };
            dfu.idle()?;
            Ok(dfu)
        }

        fn out(&self, request: u8, value: u16, data: &[u8]) -> Result<(), String> {
            self.interface
                .control_out(ControlOut { control_type: ControlType::Class, recipient: Recipient::Interface, request, value, index: 0, data }, WAIT)
                .wait()
                .map_err(|e| format!("DFU request {request} failed: {e}"))
        }
        fn input(&self, request: u8, value: u16, length: u16) -> Result<Vec<u8>, String> {
            self.interface
                .control_in(ControlIn { control_type: ControlType::Class, recipient: Recipient::Interface, request, value, index: 0, length }, WAIT)
                .wait()
                .map_err(|e| format!("DFU request {request} failed: {e}"))
        }
        /// (status, how long to wait, state)
        fn status(&self) -> Result<(u8, Duration, u8), String> {
            let s = self.input(GETSTATUS, 0, 6)?;
            if s.len() < 6 {
                return Err("Short DFU status".into());
            }
            Ok((s[0], Duration::from_millis(u32::from_le_bytes([s[1], s[2], s[3], 0]) as u64), s[4]))
        }
        fn idle(&mut self) -> Result<(), String> {
            for _ in 0..4 {
                match self.status()?.2 {
                    STATE_IDLE => return Ok(()),
                    STATE_ERROR => self.out(CLRSTATUS, 0, &[])?,
                    _ => self.out(ABORT, 0, &[])?,
                }
            }
            Err("The DFU bootloader does not become idle".into())
        }
        /// A download runs only when its status is read, so the busy state is waited out here.
        fn download(&mut self, block: u16, data: &[u8]) -> Result<(), String> {
            self.out(DNLOAD, block, data)?;
            let end = std::time::Instant::now() + Duration::from_secs(40);
            loop {
                let (status, wait, state) = self.status()?;
                match state {
                    STATE_DNLOAD_IDLE if status == 0 => return Ok(()),
                    STATE_BUSY if status == 0 => std::thread::sleep(wait.min(Duration::from_secs(5))),
                    _ => {
                        let _ = self.out(CLRSTATUS, 0, &[]);
                        return Err(match status {
                            1 | 8 => format!("The chip refused the address (DFU status {status})"),
                            11 => "The chip's flash is protected".into(),
                            _ => format!("The chip reported DFU status {status} in state {state}"),
                        });
                    }
                }
                if std::time::Instant::now() > end {
                    return Err("The chip did not finish the operation in 40 s".into());
                }
            }
        }
        fn command(&mut self, code: u8, address: u32) -> Result<(), String> {
            let a = address.to_le_bytes();
            self.download(0, &[code, a[0], a[1], a[2], a[3]])
        }
        /// Starts the firmware at the beginning of flash. The device leaves the bus, so errors here mean nothing.
        pub fn leave(mut self) {
            if let Some(start) = self.sectors.first().map(|s| s.address) {
                let _ = self.idle();
                if self.command(0x21, start).is_ok() && self.out(DNLOAD, 0, &[]).is_ok() {
                    let state = self.status().map(|s| s.2);
                    if state == Ok(STATE_MANIFEST) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }
        pub fn flash_size(&self) -> usize {
            self.sectors.iter().map(|s| s.size as usize).sum()
        }
    }

    impl Chip for Dfu {
        fn block(&self) -> usize {
            self.block
        }
        fn erase(&mut self, address: u32) -> Result<(), String> {
            self.command(0x41, address).map_err(|e| format!("Erase at 0x{address:08x}: {e}"))
        }
        fn write(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
            self.command(0x21, address)?;
            // Block 2 lands on the address that was set.
            self.download(2, data).map_err(|e| format!("Write at 0x{address:08x}: {e}"))
        }
        fn read(&mut self, address: u32, len: usize, progress: &mut dyn FnMut(usize)) -> Result<Vec<u8>, String> {
            self.idle()?;
            self.command(0x21, address)?;
            self.idle()?;
            let mut out = Vec::with_capacity(len);
            let mut block = 2u16;
            while out.len() < len {
                let want = self.block.min(len - out.len());
                let part = self.input(UPLOAD, block, want as u16).map_err(|e| format!("Read at 0x{:08x}: {e}. The chip may be read-protected", address as usize + out.len()))?;
                if part.is_empty() {
                    break;
                }
                out.extend_from_slice(&part);
                block += 1;
                progress(out.len());
            }
            self.idle()?;
            Ok(out)
        }
    }

    /// Waits for a board to appear in DFU after it was asked to restart.
    pub fn wait_open(limit: Duration) -> Result<Dfu, String> {
        let end = std::time::Instant::now() + limit;
        loop {
            match Dfu::open() {
                Ok(d) => return Ok(d),
                Err(e) if std::time::Instant::now() > end => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_of_common_chips() {
        let f405 = layout("@Internal Flash  /0x08000000/04*016Kg,01*064Kg,07*128Kg").unwrap();
        assert_eq!(f405.len(), 12);
        assert_eq!(f405.iter().map(|s| s.size).sum::<u32>(), 1024 * 1024);
        assert_eq!(f405[4], Sector { address: 0x0801_0000, size: 64 * 1024, readable: true, writable: true });
        assert_eq!(layout("@Internal Flash   /0x08000000/16*128Kg").unwrap().len(), 16);
        assert!(!layout("@OTP Memory /0x1FFF7800/01*512 e,01*016 e").unwrap().is_empty());
        assert!(layout("@Internal Flash").is_err());
    }

    struct Fake {
        mem: Vec<u8>,
        broken: Option<usize>,
    }
    impl Chip for Fake {
        fn block(&self) -> usize {
            16
        }
        fn erase(&mut self, address: u32) -> Result<(), String> {
            let at = (address - 0x0800_0000) as usize;
            self.mem[at..at + 64].fill(0xff);
            Ok(())
        }
        fn write(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
            let at = (address - 0x0800_0000) as usize;
            for (m, d) in self.mem[at..].iter_mut().zip(data) {
                *m &= d;
            }
            if let Some(b) = self.broken {
                self.mem[b] ^= 1;
            }
            Ok(())
        }
        fn read(&mut self, address: u32, len: usize, _: &mut dyn FnMut(usize)) -> Result<Vec<u8>, String> {
            let at = (address - 0x0800_0000) as usize;
            Ok(self.mem[at..at + len].to_vec())
        }
    }

    #[test]
    fn the_whole_flash_is_erased_written_and_checked() {
        let sectors = layout("@Internal Flash /0x08000000/04*064Bg").unwrap();
        let image: Vec<u8> = (0..100u8).collect();
        let mut chip = Fake { mem: vec![0; 256], broken: None };
        program(&mut chip, &sectors, &image, &mut |_, _, _| {}).unwrap();
        assert_eq!(&chip.mem[..100], &image[..]);
        assert!(chip.mem[100..].iter().all(|b| *b == 0xff));
        let mut chip = Fake { mem: vec![0; 256], broken: Some(5) };
        let e = program(&mut chip, &sectors, &image, &mut |_, _, _| {}).unwrap_err();
        assert!(e.contains("0x08000005"), "{e}");
    }

    #[test]
    fn dfu_serial_comes_from_the_chip_id() {
        assert_eq!(serial_of("04030201080706050c0b0a09").unwrap(), "0C0E0A0A0807");
        assert!(serial_of("12").is_none());
    }
}
