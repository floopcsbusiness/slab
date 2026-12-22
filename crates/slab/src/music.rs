//! What music is playing on the computer, for wallpapers that show it.
use crate::wall::Music;
use serde_json::json;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use windows::Media::Control::*;
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};

/// Listens as long as it exists.
pub struct Listener {
    stop: Sender<()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

/// `tell` is called from another thread for every change, and at first with everything.
pub fn listen(tell: impl Fn(Music) + Send + 'static) -> Listener {
    let (stop, wake) = channel();
    std::thread::Builder::new()
        .name("music".into())
        .spawn(move || {
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let _ = run(&wake, &tell);
        })
        .expect("start a thread");
    Listener { stop }
}

fn run(wake: &Receiver<()>, tell: &dyn Fn(Music)) -> windows::core::Result<()> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let mut last: Vec<Music> = Vec::new();
    let mut say = |m: Music| match last.iter_mut().find(|l| l.event == m.event) {
        Some(l) if *l == m => {}
        Some(l) => {
            *l = m.clone();
            tell(m);
        }
        None => {
            last.push(m.clone());
            tell(m);
        }
    };
    say(Music { event: "Status", data: json!({ "enabled": true }), cover: None });
    let mut song = String::new();
    loop {
        // Looking twice a second costs next to nothing and works with players that forget to announce changes.
        let session = manager.GetCurrentSession().ok();
        let state = session.as_ref().and_then(|s| s.GetPlaybackInfo().ok()?.PlaybackStatus().ok());
        let state = match state {
            Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) => 1,
            Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused) => 2,
            _ => 0,
        };
        if let Some(p) = session.as_ref().and_then(|s| s.TryGetMediaPropertiesAsync().ok()?.join().ok()) {
            let t = |s: windows::core::Result<windows::core::HSTRING>| s.map(|s| s.to_string()).unwrap_or_default();
            let genres = p.Genres().map(|g| g.into_iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let data = json!({
                "title": t(p.Title()), "artist": t(p.Artist()), "subTitle": t(p.Subtitle()), "albumTitle": t(p.AlbumTitle()),
                "albumArtist": t(p.AlbumArtist()), "genres": genres, "contentType": "music",
            });
            let now = data.to_string();
            say(Music { event: "Properties", data, cover: None });
            if now != song {
                // Covers often arrive a moment after the title.
                let cover = (0..4).find_map(|i| {
                    std::thread::sleep(Duration::from_millis(if i == 0 { 60 } else { 250 }));
                    p.Thumbnail().ok().and_then(|t| read(&t).ok()).filter(|b| !b.is_empty())
                });
                song = now;
                let mut data = cover.as_ref().and_then(|c| colours(c)).unwrap_or_else(|| {
                    json!({ "primaryColor": [0.0, 0.0, 0.0], "secondaryColor": [0.5, 0.5, 0.5], "tertiaryColor": [0.25, 0.25, 0.25], "textColor": [1.0, 1.0, 1.0], "highContrastColor": [1.0, 1.0, 1.0] })
                });
                data["hasThumbnail"] = cover.is_some().into();
                say(Music { event: "Thumbnail", data, cover: cover.map(Arc::new) });
            }
        }
        say(Music { event: "Playback", data: json!({ "state": state }), cover: None });
        if let Some(t) = session.as_ref().and_then(|s| s.GetTimelineProperties().ok()) {
            let secs = |t: windows::core::Result<windows::Foundation::TimeSpan>| t.map_or(0.0, |t| t.Duration as f64 / 1e7);
            let end = secs(t.EndTime());
            // Players only report the position now and then.
            let since = t.LastUpdatedTime().map_or(0.0, |u| (now_ticks() - u.UniversalTime) as f64 / 1e7);
            let at = secs(t.Position()) + if state == 1 && (0.0..86400.0).contains(&since) { since } else { 0.0 };
            say(Music { event: "Timeline", data: json!({ "position": at.min(end).floor(), "duration": end.round() }), cover: None });
        }
        // An answer or a dropped listener both mean stop.
        if !matches!(wake.recv_timeout(Duration::from_millis(500)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
            return Ok(());
        }
    }
}

/// Tenths of microseconds since 1601, as Windows counts them.
fn now_ticks() -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
}

fn read(t: &IRandomAccessStreamReference) -> windows::core::Result<Vec<u8>> {
    let s = t.OpenReadAsync()?.join()?;
    let n = s.Size()?.min(16 << 20) as u32;
    let r = DataReader::CreateDataReader(&s)?;
    r.LoadAsync(n)?.join()?;
    let mut b = vec![0u8; n as usize];
    r.ReadBytes(&mut b)?;
    Ok(b)
}

/// The colours that stand out in a cover: the most common one, two that differ from it, and readable text.
fn colours(cover: &[u8]) -> Option<serde_json::Value> {
    let (w, h, px) = engine::gfx::decode_image(cover).ok()?;
    let step = ((w * h) as usize / 10_000).max(1);
    // Groups similar colours; stronger ones count more.
    let mut groups = vec![([0.0f32; 3], 0.0f32); 512];
    for p in px.chunks_exact(4).step_by(step) {
        let g = &mut groups[(p[0] as usize >> 5) << 6 | (p[1] as usize >> 5) << 3 | p[2] as usize >> 5];
        let c = [p[0], p[1], p[2]].map(|v| v as f32 / 255.0);
        let strong = c.iter().fold(0.0f32, |a, b| a.max(*b)) - c.iter().fold(1.0f32, |a, b| a.min(*b));
        let weight = 0.35 + strong;
        (0..3).for_each(|i| g.0[i] += c[i] * weight);
        g.1 += weight;
    }
    let mut found: Vec<([f32; 3], f32)> = groups.iter().filter(|g| g.1 > 0.0).map(|g| (g.0.map(|v| v / g.1), g.1)).collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let far = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
    let mut pick: Vec<[f32; 3]> = Vec::new();
    for near in [0.45, 0.2, 0.0] {
        for (c, _) in &found {
            if pick.len() < 3 && pick.iter().all(|p| far(p, c) > near) {
                pick.push(*c);
            }
        }
    }
    while pick.len() < 3 {
        pick.push(*pick.first()?);
    }
    let bright = |c: &[f32; 3]| c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114;
    let contrast = if bright(&pick[0]) > 0.5 { [0.0f32; 3] } else { [1.0; 3] };
    let text = pick[1..].iter().copied().find(|c| (bright(c) - bright(&pick[0])).abs() > 0.4).unwrap_or(contrast);
    Some(json!({ "primaryColor": pick[0], "secondaryColor": pick[1], "tertiaryColor": pick[2], "textColor": text, "highContrastColor": contrast }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn colours_of_a_cover() {
        let mut px = Vec::new();
        for i in 0..100 {
            px.extend(if i < 60 { [20, 30, 120, 255] } else if i < 90 { [240, 200, 40, 255] } else { [200, 20, 20, 255] });
        }
        let v = super::colours(&engine::gfx::encode_png(10, 10, &px).unwrap()).unwrap();
        let c = |k: &str| v[k].as_array().unwrap().iter().map(|c| (c.as_f64().unwrap() * 255.0).round() as i32).collect::<Vec<_>>();
        assert_eq!((c("primaryColor"), c("secondaryColor"), c("highContrastColor")), (vec![20, 30, 120], vec![240, 200, 40], vec![255, 255, 255]));
        assert_eq!(c("textColor"), [240, 200, 40]);
    }
}
