//! The few strings Pixamp writes itself, in the Omarchy language.
//!
//! Track titles and artist names come from the Player untouched. Pixamp's own
//! words follow `~/.config/omarchy/language` like every Omarchy app: English
//! and Thai are translated, anything else falls back to English.

use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Idle,
    Level,
    MinutesToNext,
    SetupAppActions,
    SetupClientId,
    SetupSoloistKey,
    SignIn,
    SignInWaiting,
    Pairing,
}

/// The Omarchy language code, for example `en` or `th`. Read once.
pub fn language() -> &'static str {
    static LANGUAGE: OnceLock<String> = OnceLock::new();
    LANGUAGE.get_or_init(|| {
        let path: PathBuf = config_home().join("omarchy/language");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| s.lines().next().map(|l| l.trim().to_ascii_lowercase()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "en".to_string())
    })
}

/// The string for `key`. `{n}` in the text stands for a number.
pub fn tr(lang: &str, key: Key) -> String {
    let thai = lang == "th" || lang.starts_with("th-");
    match (key, thai) {
        (Key::Idle, false) => "Nothing playing".to_string(),
        (Key::Idle, true) => "ไม่มีเพลงเล่นอยู่".to_string(),
        (Key::Level, _) => "LV".to_string(),
        (Key::MinutesToNext, false) => "{n} min to next level".to_string(),
        (Key::MinutesToNext, true) => "อีก {n} นาทีถึงเลเวลถัดไป".to_string(),
        (Key::SetupAppActions, false) => {
            "1 Create an app   2 Add the redirect URI   3 Save   4 Copy the Client ID".to_string()
        }
        (Key::SetupAppActions, true) => {
            "1 สร้างแอป   2 เพิ่ม redirect URI   3 บันทึก   4 คัดลอก Client ID".to_string()
        }
        (Key::SetupClientId, false) => {
            "Paste the Client ID from your Spotify app's page".to_string()
        }
        (Key::SetupClientId, true) => "วาง Client ID จากหน้าแอป Spotify ของคุณ".to_string(),
        (Key::SetupSoloistKey, false) => {
            "Generate a key on the Soloist API Key page and paste it".to_string()
        }
        (Key::SetupSoloistKey, true) => "สร้างคีย์ที่หน้า Soloist API Key แล้ววางที่นี่".to_string(),
        (Key::SignIn, false) => "Sign in to Spotify with Pixamp's Spotify app".to_string(),
        (Key::SignIn, true) => "ลงชื่อเข้าใช้ Spotify ด้วยแอป Spotify ของ Pixamp".to_string(),
        (Key::SignInWaiting, false) => "Waiting for Spotify in your browser".to_string(),
        (Key::SignInWaiting, true) => "กำลังรอ Spotify ในเบราว์เซอร์".to_string(),
        (Key::Pairing, false) => {
            "In Spotify on the same LAN, open Devices and select Pixamp (allow inbound LAN TCP if it never appears)".to_string()
        }
        (Key::Pairing, true) => {
            "เปิด Spotify บนเครือข่ายเดียวกัน เลือกอุปกรณ์ Pixamp ใน Connect (อนุญาต TCP ขาเข้าจาก LAN หากไม่ขึ้น)".to_string()
        }
    }
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_and_thai_with_english_fallback() {
        assert_eq!(tr("en", Key::Idle), "Nothing playing");
        assert_eq!(tr("th", Key::Idle), "ไม่มีเพลงเล่นอยู่");
        assert_eq!(tr("th-TH", Key::MinutesToNext), "อีก {n} นาทีถึงเลเวลถัดไป");
        assert_eq!(tr("da", Key::Idle), "Nothing playing");
        assert_eq!(tr("en", Key::Level), tr("th", Key::Level));
        assert_eq!(
            tr("th", Key::SetupClientId),
            "วาง Client ID จากหน้าแอป Spotify ของคุณ"
        );
        assert_eq!(tr("da", Key::SignIn), tr("en", Key::SignIn));
        assert_ne!(tr("en", Key::Pairing), tr("th", Key::Pairing));
    }
}
