//! The save "tick", played through PipeWire (`pw-play`).

static SAVE_WAV: &[u8] = include_bytes!("../../assets/save.wav");

pub fn play_save() {
    let p = crate::util::tmp_dir().join("save.wav");
    if !p.exists() {
        let _ = std::fs::create_dir_all(crate::util::tmp_dir());
        if std::fs::write(&p, SAVE_WAV).is_err() {
            return;
        }
    }
    crate::util::spawn_detached("pw-play", &[p.to_string_lossy().into_owned()]);
}
