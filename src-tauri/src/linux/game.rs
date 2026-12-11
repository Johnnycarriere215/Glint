//! Names the game in front (for clip names and the library filter), from
//! Hyprland's active window.

/// Apps that are never named as a game.
const NOT_GAMES: &[&str] = &[
    "firefox", "chromium", "google-chrome", "brave-browser", "zen", "vivaldi", "mpv", "vlc", "obs", "discord",
    "vesktop", "spotify", "code", "code-oss", "kitty", "alacritty", "foot", "ghostty", "org.wezfurlong.wezterm",
    "claude", "slack", "thunar", "nautilus", "org.gnome.nautilus", "steam", "glint",
];

fn active() -> Option<serde_json::Value> {
    let j = crate::util::output_of("hyprctl", &["activewindow", "-j"])?;
    serde_json::from_str(&j).ok()
}

fn looks_like_game(w: &serde_json::Value) -> bool {
    let class = w["class"].as_str().unwrap_or_default().to_lowercase();
    if class.is_empty() || NOT_GAMES.contains(&class.as_str()) {
        return false;
    }
    class.starts_with("steam_app_") || class == "gamescope" || w["fullscreen"].as_i64().unwrap_or(0) > 0
}

fn title_of(w: &serde_json::Value) -> Option<String> {
    let t = w["title"].as_str().unwrap_or_default().trim();
    let c = w["class"].as_str().unwrap_or_default().trim();
    let n = if !t.is_empty() && t.len() <= 60 { t } else { c };
    (!n.is_empty()).then(|| n.to_string())
}

/// The game in the foreground, if what's in front looks like one.
pub fn foreground_game() -> Option<String> {
    // Debug builds: GLINT_FAKE_GAME_FILE names a file holding "the game in front"
    // (empty: none), so game features can be tested without a game.
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("GLINT_FAKE_GAME_FILE") {
        let g = std::fs::read_to_string(p).unwrap_or_default().trim().to_string();
        return (!g.is_empty()).then_some(g);
    }
    let w = active()?;
    looks_like_game(&w).then(|| title_of(&w)).flatten()
}

/// Name for a clip: the game in front, if any.
pub fn foreground() -> Option<String> {
    foreground_game()
}
