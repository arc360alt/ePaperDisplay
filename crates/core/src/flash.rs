//! Finds the display's serial port and writes the bundled firmware to it.
use anyhow::{Result, anyhow, bail};
use espflash::{connection::{Connection, ResetAfterOperation, ResetBeforeOperation}, flasher::{FlashSize, Flasher}, image_format::Segment, target::{Chip, ProgressCallbacks}};
use serialport::{SerialPortInfo, SerialPortType, UsbPortInfo};
use std::time::Duration;

pub const FIRMWARE_VERSION: &str = "1.2.0";
/// The settings partition at 0x9000 is deliberately left alone, so Wi-Fi survives an update.
const PARTS: [(u32, &[u8]); 4] = [
    (0x0000, include_bytes!("../../../assets/firmware/bootloader.bin")),
    (0x8000, include_bytes!("../../../assets/firmware/partitions.bin")),
    (0xE000, include_bytes!("../../../assets/firmware/boot_app0.bin")),
    (0x10000, include_bytes!("../../../assets/firmware/firmware.bin")),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Port { pub name: String, pub detail: String, pub likely: bool }

fn all() -> Vec<SerialPortInfo> {
    // macOS lists each device twice; the cu.* one does not wait for a carrier signal.
    serialport::available_ports().unwrap_or_default().into_iter().filter(|p| !p.port_name.starts_with("/dev/tty.")).collect()
}
/// USB serial ports, most likely display first.
pub fn ports() -> Vec<Port> {
    let mut v: Vec<Port> = all().into_iter().filter_map(|p| match &p.port_type {
        SerialPortType::UsbPort(u) => {
            // The CrowPanel's USB-C socket goes through a WCH CH340.
            let likely = u.vid == 0x1A86 && matches!(u.pid, 0x7522 | 0x7523 | 0x55D3 | 0x55D4);
            let what = if likely { "CH340 – this is what the CrowPanel uses".to_string() } else { u.product.clone().unwrap_or_else(|| "USB serial device".into()) };
            Some(Port { name: p.port_name.clone(), detail: format!("{what} ({:04X}:{:04X})", u.vid, u.pid), likely })
        }
        _ => None,
    }).collect();
    v.sort_by_key(|p| (!p.likely, p.name.clone()));
    v
}

struct Bar<'a> { done: usize, now: usize, total: usize, f: &'a mut dyn FnMut(f32, &str) }
impl ProgressCallbacks for Bar<'_> {
    fn init(&mut self, _: u32, total: usize) { self.now = total.max(1); }
    fn update(&mut self, current: usize) {
        // Progress inside a part is counted in compressed blocks, so scale by the part's real size.
        let part = PARTS.iter().map(|p| p.1.len()).scan(0, |a, l| { let s = *a; *a += l; Some((s, l)) }).find(|(s, _)| *s == self.done).map_or(0, |p| p.1);
        (self.f)((self.done as f32 + part as f32 * current as f32 / self.now as f32) / self.total as f32, "Writing firmware");
    }
    fn verifying(&mut self) { (self.f)(1.0, "Checking"); }
    fn finish(&mut self, _: bool) {
        let part = PARTS.iter().map(|p| p.1.len()).scan(0, |a, l| { let s = *a; *a += l; Some((s, l)) }).find(|(s, _)| *s == self.done).map_or(0, |p| p.1);
        self.done += part;
    }
}

pub fn flash(port: &str, progress: &mut dyn FnMut(f32, &str)) -> Result<()> {
    let mut last = anyhow!("could not connect");
    for baud in [460_800, 115_200] {
        progress(0.0, "Connecting");
        match attempt(port, baud, progress) {
            Ok(()) => return Ok(()),
            Err(e) if e.downcast_ref::<WrongBoard>().is_some() => return Err(e),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    Err(last)
}

#[derive(Debug)]
struct WrongBoard(String);
impl std::fmt::Display for WrongBoard { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.0) } }
impl std::error::Error for WrongBoard {}

fn attempt(port: &str, baud: u32, progress: &mut dyn FnMut(f32, &str)) -> Result<()> {
    let usb = all().into_iter().find(|p| p.port_name == port).and_then(|p| match p.port_type { SerialPortType::UsbPort(u) => Some(u), _ => None })
        .unwrap_or(UsbPortInfo { vid: 0, pid: 0, serial_number: None, manufacturer: None, product: None });
    let serial = serialport::new(port, 115_200).timeout(Duration::from_secs(3)).open_native().map_err(|e| port_error(port, &e))?;
    let con = Connection::new(serial, usb, ResetAfterOperation::HardReset, ResetBeforeOperation::DefaultReset, 115_200);
    let mut f = Flasher::connect(con, true, true, false, None, Some(baud)).map_err(|e| anyhow!("The board did not answer: {e}. Hold BOOT while pressing RESET, then try again."))?;
    if f.chip() != Chip::Esp32s3 { bail!(WrongBoard(format!("This is an {}, not the CrowPanel's ESP32-S3. Nothing was written.", f.chip()))); }
    match f.flash_detect()? { Some(FlashSize::_8Mb) => {}, other => bail!(WrongBoard(format!("Expected 8 MB of flash, found {other:?}. Nothing was written."))) }
    f.set_flash_size(FlashSize::_8Mb);
    let segs: Vec<Segment> = PARTS.iter().map(|(addr, d)| {
        let mut v = d.to_vec();
        while v.len() % 4 != 0 { v.push(0xFF); }
        Segment { addr: *addr, data: v.into() }
    }).collect();
    let mut bar = Bar { done: 0, now: 1, total: PARTS.iter().map(|p| p.1.len()).sum(), f: progress };
    f.write_bins_to_flash(&segs, &mut bar)?;
    f.connection().reset()?;
    Ok(())
}

pub fn port_error(port: &str, e: &serialport::Error) -> anyhow::Error {
    let s = e.to_string();
    if s.contains("ermission") { return anyhow!("No permission to open {port}. On Linux, add yourself to the “dialout” (or “uucp”) group and log in again."); }
    if s.contains("busy") || s.contains("denied") { return anyhow!("{port} is in use by another program. Close any serial monitor and try again."); }
    anyhow!("Could not open {port}: {s}")
}
