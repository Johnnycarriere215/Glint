//! The clip library: listing, MP4 metadata, thumbnails, rename, delete.
//!
//! Clips are files named `Glint *.mp4` in the output folder, plus any clip
//! Glint created or renamed (tracked in `%APPDATA%\Glint\library.json`, so a
//! renamed clip doesn't vanish from the library).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};
use serde::Serialize;

use crate::util;

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Mp4Info {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Presentation times (s) of video keyframes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<f64>,
    /// Audio track names in file order (e.g. Mixed, Desktop, Microphone).
    pub audio_tracks: Vec<String>,
    /// The game the clip was made in (metadata key [`GAME_KEY`]).
    pub game: Option<String>,
    /// Moments marked while playing, in seconds (metadata key [`MARKERS_KEY`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<f64>,
    /// Where a webcam was drawn: [x, y, w, h] pixels (metadata key [`CAM_KEY`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<[u32; 4]>,
    /// Written by Glint (its video track is named "Glint Video").
    #[serde(skip)]
    pub glint: bool,
}

/// MP4 metadata key holding the game name (written with `use_metadata_tags`).
pub const GAME_KEY: &str = "glint_game";
/// MP4 metadata key holding marked moments ("1.5,12.25", seconds).
pub const MARKERS_KEY: &str = "glint_markers";
/// MP4 metadata key holding the webcam's box ("x,y,w,h" pixels).
pub const CAM_KEY: &str = "glint_cam";

fn cam_from(meta: &[u8]) -> Option<[u32; 4]> {
    let v: Vec<u32> = meta_value(meta, CAM_KEY)?.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (v.len() == 4 && v[2] > 0 && v[3] > 0).then(|| [v[0], v[1], v[2], v[3]])
}

fn markers_from(meta: &[u8]) -> Vec<f64> {
    meta_value(meta, MARKERS_KEY)
        .map(|s| s.split(',').filter_map(|x| x.trim().parse::<f64>().ok()).filter(|x| x.is_finite() && *x >= 0.0).collect())
        .unwrap_or_default()
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Milliseconds since the Unix epoch.
    pub modified: i64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio_tracks: Vec<String>,
    pub thumb: Option<String>,
    pub game: Option<String>,
    /// Starred in the library.
    pub favorite: bool,
    /// How many moments were marked in it.
    #[serde(skip_serializing_if = "is_zero")]
    pub markers: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

pub struct Library {
    /// Starred clips (lowercased paths), kept in `favorites.json`.
    favorites: Mutex<Vec<String>>,
    index_path: PathBuf,
    index: Mutex<Vec<String>>,
    cache: Mutex<HashMap<String, (u64, i64, Mp4Info)>>,
    jobs: (Mutex<usize>, Condvar),
    /// Videos from elsewhere opened in the Player this session (not listed).
    opened: Mutex<Vec<PathBuf>>,
}

impl Library {
    pub fn new() -> Self {
        let index_path = util::roaming_dir().join("library.json");
        let index = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
            .unwrap_or_default();
        let _ = std::fs::create_dir_all(util::thumbs_dir());
        let favorites = std::fs::read_to_string(util::roaming_dir().join("favorites.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
            .unwrap_or_default();
        Library {
            favorites: Mutex::new(favorites),
            index_path,
            index: Mutex::new(index),
            cache: Mutex::new(HashMap::new()),
            jobs: (Mutex::new(0), Condvar::new()),
            opened: Mutex::new(Vec::new()),
        }
    }

    fn save_index(&self, idx: &[String]) {
        if let Ok(j) = serde_json::to_string(idx) {
            let _ = std::fs::write(&self.index_path, j);
        }
    }

    /// Windows paths are case-insensitive and may use either slash; Linux paths are exact.
    #[cfg(windows)]
    fn fav_key(path: &Path) -> String {
        path.to_string_lossy().replace('/', "\\").to_lowercase()
    }

    #[cfg(not(windows))]
    fn fav_key(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    pub fn is_favorite(&self, path: &Path) -> bool {
        self.favorites.lock().contains(&Self::fav_key(path))
    }

    /// Stars or unstars a clip.
    pub fn set_favorite(&self, path: &Path, on: bool) {
        let key = Self::fav_key(path);
        let mut f = self.favorites.lock();
        f.retain(|x| *x != key);
        if on {
            f.push(key);
        }
        // Forget starred files that are gone.
        f.retain(|x| Path::new(x).exists());
        if let Ok(j) = serde_json::to_string(&*f) {
            let _ = std::fs::write(util::roaming_dir().join("favorites.json"), j);
        }
    }

    pub fn remember(&self, path: &Path) {
        let p = path.to_string_lossy().to_string();
        let mut idx = self.index.lock();
        if !idx.iter().any(|x| util::same_path(Path::new(x), path)) {
            idx.push(p);
            // Forget entries whose files are gone.
            idx.retain(|x| Path::new(x).exists());
            self.save_index(&idx);
        }
    }

    fn forget(&self, path: &Path) {
        let mut idx = self.index.lock();
        idx.retain(|x| !util::same_path(Path::new(x), path));
        self.save_index(&idx);
    }

    /// Lets the Player and editor act on a video from outside the clips folder.
    pub fn open_external(&self, path: &Path) {
        let mut o = self.opened.lock();
        if !o.iter().any(|x| util::same_path(x, path)) {
            o.push(path.to_path_buf());
        }
    }

    /// True if `path` was opened from elsewhere (see [`Self::open_external`]).
    pub fn is_opened(&self, path: &Path) -> bool {
        self.opened.lock().iter().any(|x| util::same_path(x, path))
    }

    /// True if `path` is a clip this library may act on.
    pub fn is_clip(&self, path: &Path, output_dir: &Path) -> bool {
        if path.is_file() && self.is_opened(path) {
            return true;
        }
        let is_mp4 = path.extension().map(|e| e.eq_ignore_ascii_case("mp4")).unwrap_or(false);
        if !is_mp4 || !path.is_file() {
            return false;
        }
        let in_output = path.parent().map(|p| util::same_path(p, output_dir)).unwrap_or(false);
        in_output || self.index.lock().iter().any(|x| util::same_path(Path::new(x), path))
    }

    pub fn list(&self, output_dir: &Path) -> Vec<ClipInfo> {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(output_dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let lower = name.to_lowercase();
                if !lower.ends_with(".mp4") || lower.starts_with('.') {
                    continue;
                }
                // Clips are named after the game now, so other videos in the
                // folder are told apart by Glint's own track name.
                if lower.starts_with("glint ") || self.is_glint_file(&e.path()) {
                    paths.push(e.path());
                }
            }
        }
        for p in self.index.lock().iter() {
            let pb = PathBuf::from(p);
            if pb.is_file() && !paths.iter().any(|x| util::same_path(x, &pb)) {
                paths.push(pb);
            }
        }
        paths.iter().filter_map(|p| self.info(p)).collect()
    }

    /// True if Glint wrote this MP4 (cached with the rest of its metadata).
    fn is_glint_file(&self, path: &Path) -> bool {
        self.mp4(path).map(|m| m.glint).unwrap_or(false)
    }

    /// Parsed metadata (without keyframes), cached by size and mtime.
    fn mp4(&self, path: &Path) -> Option<Mp4Info> {
        let (size, modified) = stat(path).ok()?;
        let key = path.to_string_lossy().to_lowercase();
        if let Some(c) = self.cache.lock().get(&key).filter(|c| c.0 == size && c.1 == modified) {
            return Some(c.2.clone());
        }
        let mut light = parse_mp4(path).unwrap_or_default();
        light.keyframes.clear();
        self.cache.lock().insert(key, (size, modified, light.clone()));
        Some(light)
    }

    pub fn info(&self, path: &Path) -> Option<ClipInfo> {
        let meta = std::fs::metadata(path).ok()?;
        let size = meta.len();
        let modified = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mp4 = self.mp4(path).unwrap_or_default();
        let thumb = thumb_path(path, size, modified);
        Some(ClipInfo {
            path: path.to_string_lossy().to_string(),
            name: path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            size,
            modified,
            duration: mp4.duration,
            width: mp4.width,
            height: mp4.height,
            fps: mp4.fps,
            audio_tracks: mp4.audio_tracks,
            game: mp4.game,
            markers: mp4.markers.len(),
            favorite: self.is_favorite(path),
            thumb: thumb.exists().then(|| thumb.to_string_lossy().to_string()),
        })
    }

    /// Limits concurrent FFmpeg thumbnail jobs.
    fn with_slot<T>(&self, f: impl FnOnce() -> T) -> T {
        {
            let (m, cv) = &self.jobs;
            let mut n = m.lock();
            while *n >= 3 {
                cv.wait(&mut n);
            }
            *n += 1;
        }
        let r = f();
        let (m, cv) = &self.jobs;
        *m.lock() -= 1;
        cv.notify_one();
        r
    }

    /// Cached thumbnail (480 px wide) of a keyframe near the middle.
    pub fn thumbnail(&self, path: &Path) -> Result<PathBuf, String> {
        let (size, modified) = stat(path)?;
        let out = thumb_path(path, size, modified);
        if out.exists() {
            return Ok(out);
        }
        let dur = self.info(path).map(|i| i.duration).unwrap_or(0.0);
        let at = if dur > 4.0 { dur / 2.0 } else { 0.0 };
        let args: Vec<String> = vec![
            "-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
            "-skip_frame".into(), "nokey".into(), "-noaccurate_seek".into(),
            "-ss".into(), format!("{at:.3}"), "-i".into(), path.to_string_lossy().into_owned(),
            "-frames:v".into(), "1".into(), "-an".into(),
            "-vf".into(), "scale=480:-2:flags=bilinear".into(), "-q:v".into(), "4".into(),
            "-update".into(), "1".into(), out.to_string_lossy().into_owned(),
        ];
        self.run_thumb_job(&args, &out)
    }

    /// Cached horizontal strip of 12 frames for hover scrubbing.
    pub fn sprite(&self, path: &Path) -> Result<PathBuf, String> {
        let (size, modified) = stat(path)?;
        let out = thumb_path(path, size, modified).with_file_name(format!(
            "{}_strip.jpg",
            thumb_path(path, size, modified).file_stem().unwrap().to_string_lossy()
        ));
        if out.exists() {
            return Ok(out);
        }
        let dur = self.info(path).map(|i| i.duration).unwrap_or(0.0).max(1.0);
        let n = 12;
        let args: Vec<String> = vec![
            "-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
            "-skip_frame".into(), "nokey".into(), "-i".into(), path.to_string_lossy().into_owned(),
            "-an".into(), "-vf".into(),
            // eof_action=pass: keep the last frame when keyframes end just short of the final slot.
            format!("fps={n}/{dur:.3}:eof_action=pass,scale=240:-2:flags=bilinear,tile={n}x1"),
            "-frames:v".into(), "1".into(), "-q:v".into(), "6".into(),
            "-update".into(), "1".into(), out.to_string_lossy().into_owned(),
        ];
        self.run_thumb_job(&args, &out)
    }

    fn run_thumb_job(&self, args: &[String], out: &Path) -> Result<PathBuf, String> {
        let tmp_out = out.with_extension("tmp.jpg");
        let mut a = args.to_vec();
        if let Some(last) = a.last_mut() {
            *last = tmp_out.to_string_lossy().into_owned();
        }
        let res = self.with_slot(|| util::run_ffmpeg(&a, Duration::from_secs(20)));
        match res {
            Ok(o) if o.ok && tmp_out.exists() => {
                std::fs::rename(&tmp_out, out).map_err(|e| e.to_string())?;
                Ok(out.to_path_buf())
            }
            Ok(o) => {
                let _ = std::fs::remove_file(&tmp_out);
                Err(util::last_lines(&o.stderr, 2))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn rename(&self, path: &Path, new_name: &str) -> Result<PathBuf, String> {
        let stem = util::sanitize_file_stem(new_name.trim().trim_end_matches(".mp4"));
        if stem.is_empty() {
            return Err("Enter a name".into());
        }
        let dir = path.parent().ok_or("Invalid path")?;
        let target = dir.join(format!("{stem}.mp4"));
        if util::same_path(&target, path) {
            return Ok(target);
        }
        if target.exists() {
            return Err("A file with that name already exists".into());
        }
        let old = stat(path).ok();
        std::fs::rename(path, &target).map_err(|e| format!("Couldn't rename: {e}"))?;
        self.forget(path);
        self.remember(&target);
        if self.is_favorite(path) {
            self.set_favorite(&target, true);
            self.set_favorite(path, false);
        }
        if let (Some((s, m)), Ok((s2, m2))) = (old, stat(&target)) {
            let _ = std::fs::rename(thumb_path(path, s, m), thumb_path(&target, s2, m2));
        }
        Ok(target)
    }

    /// Moves a clip to the Recycle Bin.
    pub fn delete(&self, path: &Path) -> Result<(), String> {
        let st = stat(path).ok();
        trash::delete(path).map_err(|e| format!("Couldn't move to Recycle Bin: {e}"))?;
        self.forget(path);
        self.set_favorite(path, false);
        if let Some((s, m)) = st {
            let t = thumb_path(path, s, m);
            let _ = std::fs::remove_file(&t);
            let _ = std::fs::remove_file(t.with_file_name(format!(
                "{}_strip.jpg",
                t.file_stem().unwrap().to_string_lossy()
            )));
        }
        Ok(())
    }
}

fn stat(path: &Path) -> Result<(u64, i64), String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let t = m
        .modified()
        .ok()
        .and_then(|x| x.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Ok((m.len(), t))
}

fn thumb_path(path: &Path, size: u64, modified: i64) -> PathBuf {
    let key = format!("{}|{size}|{modified}", path.to_string_lossy().to_lowercase());
    util::thumbs_dir().join(format!("{:016x}.jpg", util::fnv1a64(key.as_bytes())))
}

// ------------------------------------------------------------------ MP4 parsing

struct Track {
    handler: [u8; 4],
    name: String,
    width: u32,
    height: u32,
    timescale: u32,
    media_duration: u64,
    media_time: i64,
    edit_duration: Option<u64>,
    stts: Vec<(u32, u32)>,
    stss: Option<Vec<u32>>,
    samples: u32,
}

fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn be64(b: &[u8], o: usize) -> u64 {
    u64::from_be_bytes(b[o..o + 8].try_into().unwrap())
}

/// Iterates the child boxes of `buf`, yielding (type, body).
fn boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut o = 0usize;
    while o + 8 <= buf.len() {
        let mut size = be32(buf, o) as u64;
        let ty: [u8; 4] = buf[o + 4..o + 8].try_into().unwrap();
        let mut hdr = 8u64;
        if size == 1 {
            if o + 16 > buf.len() {
                break;
            }
            size = be64(buf, o + 8);
            hdr = 16;
        } else if size == 0 {
            size = (buf.len() - o) as u64;
        }
        if size < hdr || o as u64 + size > buf.len() as u64 {
            break;
        }
        out.push((ty, &buf[o + hdr as usize..o + size as usize]));
        o += size as usize;
    }
    out
}

/// Reads duration, size, fps, keyframes and audio track names from an MP4.
pub fn parse_mp4(path: &Path) -> Option<Mp4Info> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    let mut moov: Option<Vec<u8>> = None;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = be32(&h, 0) as u64;
        let mut hdr = 8u64;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = be64(&h, 8);
            hdr = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < hdr {
            return None;
        }
        if &h[4..8] == b"moov" {
            if size > 256 * 1024 * 1024 {
                return None;
            }
            let mut body = vec![0u8; (size - hdr) as usize];
            f.read_exact(&mut body).ok()?;
            moov = Some(body);
            break;
        }
        pos += size;
    }
    let moov = moov?;
    let mut info = Mp4Info::default();
    let mut movie_ts = 1000u32;
    let mut movie_dur = 0u64;
    let mut tracks: Vec<Track> = Vec::new();
    for (ty, body) in boxes(&moov) {
        match &ty {
            b"mvhd" if body.len() >= 32 => {
                if body[0] == 1 {
                    movie_ts = be32(body, 20);
                    movie_dur = be64(body, 24);
                } else {
                    movie_ts = be32(body, 12);
                    movie_dur = be32(body, 16) as u64;
                }
            }
            b"trak" => {
                if let Some(t) = parse_trak(body) {
                    tracks.push(t);
                }
            }
            b"meta" => {
                info.game = info.game.or_else(|| meta_value(body, GAME_KEY));
                if info.markers.is_empty() {
                    info.markers = markers_from(body);
                }
                info.camera = info.camera.or_else(|| cam_from(body));
            }
            b"udta" => {
                for (uty, ub) in boxes(body) {
                    if &uty == b"meta" {
                        info.game = info.game.or_else(|| meta_value(ub, GAME_KEY));
                        if info.markers.is_empty() {
                            info.markers = markers_from(ub);
                        }
                        info.camera = info.camera.or_else(|| cam_from(ub));
                    }
                }
            }
            _ => {}
        }
    }
    info.duration = if movie_ts > 0 { movie_dur as f64 / movie_ts as f64 } else { 0.0 };
    for t in &tracks {
        match &t.handler {
            b"vide" if info.width == 0 => {
                info.glint = t.name == "Glint Video";
                info.width = t.width;
                info.height = t.height;
                let edited = t.edit_duration.map(|d| d as f64 / movie_ts.max(1) as f64);
                let media = t.media_duration as f64 / t.timescale.max(1) as f64;
                let secs = if media > 0.0 { media } else { edited.unwrap_or(0.0) };
                if secs > 0.0 {
                    info.fps = ((t.samples as f64 / secs) * 100.0).round() / 100.0;
                }
                // keyframe presentation times
                let mut dts: u64 = 0;
                let mut sample = 1u32;
                let mut times: Vec<f64> = Vec::new();
                let sync = t.stss.as_ref();
                let mut si = 0usize;
                'outer: for &(count, delta) in &t.stts {
                    for _ in 0..count {
                        let is_key = match sync {
                            None => true,
                            Some(s) => {
                                while si < s.len() && s[si] < sample {
                                    si += 1;
                                }
                                si < s.len() && s[si] == sample
                            }
                        };
                        if is_key {
                            times.push((dts as i64 - t.media_time) as f64 / t.timescale.max(1) as f64);
                            if times.len() > 100_000 {
                                break 'outer;
                            }
                        }
                        dts += delta as u64;
                        sample += 1;
                    }
                }
                info.keyframes = times;
            }
            b"soun" => info.audio_tracks.push(if t.name.is_empty() {
                format!("Track {}", info.audio_tracks.len() + 1)
            } else {
                t.name.clone()
            }),
            _ => {}
        }
    }
    Some(info)
}

/// Reads `key` from a QuickTime-style `meta` box (hdlr "mdta" + keys + ilst),
/// as FFmpeg writes it with `-movflags use_metadata_tags`.
fn meta_value(meta: &[u8], key: &str) -> Option<String> {
    // `meta` is a full box in MP4 (4 bytes of version/flags) but not in QuickTime.
    let children = {
        let full = if meta.len() > 4 { boxes(&meta[4..]) } else { Vec::new() };
        if full.iter().any(|(t, _)| t == b"keys" || t == b"ilst") {
            full
        } else {
            boxes(meta)
        }
    };
    let keys = children.iter().find(|(t, _)| t == b"keys")?.1;
    let ilst = children.iter().find(|(t, _)| t == b"ilst")?.1;
    if keys.len() < 8 {
        return None;
    }
    let n = be32(keys, 4) as usize;
    let mut o = 8usize;
    let mut index = None;
    for i in 0..n {
        if o + 8 > keys.len() {
            break;
        }
        let size = be32(keys, o) as usize;
        if size < 8 || o + size > keys.len() {
            break;
        }
        if &keys[o + 8..o + size] == key.as_bytes() {
            index = Some(i as u32 + 1);
            break;
        }
        o += size;
    }
    let index = index?;
    for (ty, item) in boxes(ilst) {
        if u32::from_be_bytes(ty) != index {
            continue;
        }
        for (dty, data) in boxes(item) {
            if &dty == b"data" && data.len() > 8 {
                let v = String::from_utf8_lossy(&data[8..]).trim().to_string();
                return (!v.is_empty()).then_some(v);
            }
        }
    }
    None
}

fn parse_trak(trak: &[u8]) -> Option<Track> {
    let mut t = Track {
        handler: [0; 4],
        name: String::new(),
        width: 0,
        height: 0,
        timescale: 1,
        media_duration: 0,
        media_time: 0,
        edit_duration: None,
        stts: Vec::new(),
        stss: None,
        samples: 0,
    };
    for (ty, body) in boxes(trak) {
        match &ty {
            b"tkhd" if body.len() >= 84 => {
                let n = body.len();
                t.width = be32(body, n - 8) >> 16;
                t.height = be32(body, n - 4) >> 16;
            }
            b"edts" => {
                for (ety, eb) in boxes(body) {
                    if &ety == b"elst" && eb.len() >= 8 {
                        let v = eb[0];
                        let n = be32(eb, 4) as usize;
                        let mut o = 8usize;
                        for _ in 0..n {
                            let (dur, mt) = if v == 1 {
                                if o + 20 > eb.len() {
                                    break;
                                }
                                let r = (be64(eb, o), be64(eb, o + 8) as i64);
                                o += 20;
                                r
                            } else {
                                if o + 12 > eb.len() {
                                    break;
                                }
                                let r = (be32(eb, o) as u64, be32(eb, o + 4) as i32 as i64);
                                o += 12;
                                r
                            };
                            if mt >= 0 {
                                t.media_time = mt;
                                t.edit_duration = Some(dur);
                                break;
                            }
                        }
                    }
                }
            }
            b"mdia" => {
                for (mty, mb) in boxes(body) {
                    match &mty {
                        b"mdhd" if mb.len() >= 24 => {
                            if mb[0] == 1 {
                                t.timescale = be32(mb, 20);
                                t.media_duration = be64(mb, 24);
                            } else {
                                t.timescale = be32(mb, 12);
                                t.media_duration = be32(mb, 16) as u64;
                            }
                        }
                        b"hdlr" if mb.len() >= 24 => {
                            t.handler.copy_from_slice(&mb[8..12]);
                            let name = &mb[24..];
                            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                            t.name = String::from_utf8_lossy(&name[..end]).trim().to_string();
                        }
                        b"minf" => {
                            for (nty, nb) in boxes(mb) {
                                if &nty != b"stbl" {
                                    continue;
                                }
                                for (sty, sb) in boxes(nb) {
                                    match &sty {
                                        b"stts" if sb.len() >= 8 => {
                                            let n = be32(sb, 4) as usize;
                                            for i in 0..n {
                                                let o = 8 + i * 8;
                                                if o + 8 > sb.len() {
                                                    break;
                                                }
                                                t.stts.push((be32(sb, o), be32(sb, o + 4)));
                                            }
                                        }
                                        b"stss" if sb.len() >= 8 => {
                                            let n = be32(sb, 4) as usize;
                                            let mut v = Vec::with_capacity(n);
                                            for i in 0..n {
                                                let o = 8 + i * 4;
                                                if o + 4 > sb.len() {
                                                    break;
                                                }
                                                v.push(be32(sb, o));
                                            }
                                            t.stss = Some(v);
                                        }
                                        b"stsz" if sb.len() >= 12 => t.samples = be32(sb, 8),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Some(t)
}
