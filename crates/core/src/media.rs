//! What is playing right now, from the operating system's own media session.
use std::{sync::Arc, time::Instant};

#[derive(Clone, Default)]
pub struct Media {
    pub title: String, pub artist: String, pub album: String, pub app: String,
    pub playing: bool,
    pub elapsed: f64, pub duration: f64,
    /// When `elapsed` was true.
    pub at: Option<Instant>,
    pub art: Option<Arc<image::GrayImage>>,
}
impl Media {
    pub fn position(&self) -> f64 {
        let e = self.elapsed + if self.playing { self.at.map_or(0.0, |a| a.elapsed().as_secs_f64()) } else { 0.0 };
        if self.duration > 0.0 { e.clamp(0.0, self.duration) } else { e.max(0.0) }
    }
    pub fn key(&self) -> (String, String, bool, bool) { (self.title.clone(), self.artist.clone(), self.playing, self.art.is_some()) }
}
#[allow(dead_code)]
fn shrink(i: image::DynamicImage) -> Arc<image::GrayImage> { Arc::new(i.thumbnail(544, 544).to_luma8()) }

#[cfg(target_os = "macos")]
mod os {
    use super::*;
    use std::time::{Duration, SystemTime};
    pub struct Source { np: media_remote::NowPlayingPerl, art_for: String, art: Option<Arc<image::GrayImage>> }
    impl Source {
        pub fn new() -> Self { Self { np: media_remote::NowPlayingPerl::new(), art_for: String::new(), art: None } }
        pub fn poll(&mut self) -> Option<Media> {
            let g = self.np.get_info();
            let i = g.as_ref()?;
            let title = i.title.clone().filter(|t| !t.is_empty())?;
            let key = format!("{title}|{:?}|{:?}", i.artist, i.album);
            if key != self.art_for { self.art_for = key; self.art = None; }
            if self.art.is_none() { self.art = i.album_cover.clone().map(shrink); }
            let age = i.info_update_time.and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or(Duration::ZERO);
            Some(Media {
                title, artist: i.artist.clone().unwrap_or_default(), album: i.album.clone().unwrap_or_default(),
                app: i.bundle_name.clone().unwrap_or_default(), playing: i.is_playing.unwrap_or(false),
                elapsed: i.elapsed_time.unwrap_or(0.0), duration: i.duration.unwrap_or(0.0),
                at: Instant::now().checked_sub(age), art: self.art.clone(),
            })
        }
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use windows::{Media::Control::*, Storage::Streams::DataReader};
    pub struct Source { mgr: Option<GlobalSystemMediaTransportControlsSessionManager>, art_for: String, art: Option<Arc<image::GrayImage>> }
    impl Source {
        pub fn new() -> Self {
            let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.join()).ok();
            Self { mgr, art_for: String::new(), art: None }
        }
        pub fn poll(&mut self) -> Option<Media> { self.read().ok() }
        fn read(&mut self) -> windows::core::Result<Media> {
            let mgr = self.mgr.as_ref().ok_or_else(windows::core::Error::empty)?;
            let s = mgr.GetCurrentSession()?;
            let p = s.TryGetMediaPropertiesAsync()?.join()?;
            let title = p.Title()?.to_string();
            if title.is_empty() { return Err(windows::core::Error::empty()); }
            let artist = p.Artist()?.to_string();
            let key = format!("{title}|{artist}");
            if key != self.art_for { self.art_for = key; self.art = None; }
            if self.art.is_none() {
                self.art = (|| -> windows::core::Result<Option<Arc<image::GrayImage>>> {
                    let st = p.Thumbnail()?.OpenReadAsync()?.join()?;
                    let n = st.Size()? as u32;
                    if n == 0 || n > 16 << 20 { return Ok(None); }
                    let r = DataReader::CreateDataReader(&st)?;
                    r.LoadAsync(n)?.join()?;
                    let mut b = vec![0u8; n as usize];
                    r.ReadBytes(&mut b)?;
                    Ok(image::load_from_memory(&b).ok().map(shrink))
                })().ok().flatten();
            }
            let t = s.GetTimelineProperties()?;
            let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
            // LastUpdatedTime is a FILETIME-style count of 100 ns ticks since 1601.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64 / 100) + 116_444_736_000_000_000;
            let age = ((now - t.LastUpdatedTime()?.UniversalTime).max(0) as f64 / 1e7).min(86400.0);
            Ok(Media {
                title, artist, album: p.AlbumTitle()?.to_string(), app: s.SourceAppUserModelId()?.to_string(), playing,
                elapsed: t.Position()?.Duration as f64 / 1e7, duration: t.EndTime()?.Duration as f64 / 1e7,
                at: Instant::now().checked_sub(std::time::Duration::from_secs_f64(age)), art: self.art.clone(),
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use std::collections::HashMap;
    use zbus::{blocking::{Connection, Proxy, fdo::DBusProxy}, zvariant::OwnedValue};
    pub struct Source { bus: Option<Connection>, art_for: String, art: Option<Arc<image::GrayImage>> }
    impl Source {
        pub fn new() -> Self { Self { bus: Connection::session().ok(), art_for: String::new(), art: None } }
        pub fn poll(&mut self) -> Option<Media> {
            let bus = self.bus.clone()?;
            let names = DBusProxy::new(&bus).ok()?.list_names().ok()?;
            let mut found: Option<(Media, String)> = None;
            for n in names.iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.")) {
                let Ok(p) = Proxy::new(&bus, n.to_string(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") else { continue };
                let Ok(status) = p.get_property::<String>("PlaybackStatus") else { continue };
                if status == "Stopped" { continue; }
                let Ok(md) = p.get_property::<HashMap<String, OwnedValue>>("Metadata") else { continue };
                let s = |k: &str| md.get(k).and_then(|v| String::try_from(v.clone()).ok()).unwrap_or_default();
                let title = s("xesam:title");
                if title.is_empty() { continue; }
                let artist = md.get("xesam:artist").and_then(|v| Vec::<String>::try_from(v.clone()).ok()).unwrap_or_default().join(", ");
                let len = md.get("mpris:length").and_then(|v| i64::try_from(v.clone()).ok().or_else(|| u64::try_from(v.clone()).ok().map(|u| u as i64))).unwrap_or(0);
                let m = Media { title, artist, album: s("xesam:album"), app: n.trim_start_matches("org.mpris.MediaPlayer2.").to_string(),
                    playing: status == "Playing", elapsed: p.get_property::<i64>("Position").unwrap_or(0) as f64 / 1e6, duration: len as f64 / 1e6,
                    at: Some(Instant::now()), art: None };
                let better = found.as_ref().is_none_or(|(f, _)| m.playing && !f.playing);
                if better { found = Some((m, s("mpris:artUrl"))); }
            }
            let (mut m, url) = found?;
            if url != self.art_for { self.art_for = url.clone(); self.art = load_art(&url); }
            m.art = self.art.clone();
            Some(m)
        }
    }
    fn load_art(url: &str) -> Option<Arc<image::GrayImage>> {
        let bytes = if let Some(p) = url.strip_prefix("file://") { std::fs::read(crate::data::percent_decode(p)).ok()? }
            else if url.starts_with("http") { crate::data::get_bytes(url).ok()? } else { return None };
        image::load_from_memory(&bytes).ok().map(shrink)
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod os { pub struct Source; impl Source { pub fn new() -> Self { Self } pub fn poll(&mut self) -> Option<super::Media> { None } } }

pub use os::Source;
