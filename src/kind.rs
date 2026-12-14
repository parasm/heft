//! The three kinds of space hog the map picks out in colour. Everything else stays neutral.
//!
//! Only three, on purpose: in a treemap any two tiles can end up side by side, and three is as many
//! hues as stay distinguishable for every pair (including with colour-blindness).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    Other = 0,
    Games = 1,
    Models = 2,
    Media = 3,
}

impl Kind {
    /// The coloured kinds, in the fixed order their colours are assigned.
    pub const COLOURED: [Kind; 3] = [Kind::Games, Kind::Models, Kind::Media];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Games => "Games",
            Kind::Models => "AI models",
            Kind::Media => "Photos, video & audio",
            Kind::Other => "Everything else",
        }
    }

    pub fn from_u8(v: u8) -> Kind {
        match v {
            1 => Kind::Games,
            2 => Kind::Models,
            3 => Kind::Media,
            _ => Kind::Other,
        }
    }
}

/// Folders whose whole contents belong to one kind, whatever the files inside are called.
/// Game libraries and model caches hold their bulk in files with meaningless extensions
/// (`.pak`, `.bin`, or none at all), so the folder is the only reliable signal.
pub fn folder_kind(name: &str) -> Option<Kind> {
    const GAMES: [&str; 13] = [
        "steamapps",
        "steamlibrary",
        "epic games",
        "xboxgames",
        "riot games",
        "gog games",
        "ea games",
        "origin games",
        "rockstar games",
        "ubisoft game launcher",
        "battle.net games",
        "modifiablewindowsapps",
        "games",
    ];
    const MODELS: [&str; 6] = [".ollama", "huggingface", ".lmstudio", "lm-studio", "stable-diffusion-webui", "comfyui"];
    if GAMES.iter().any(|g| name.eq_ignore_ascii_case(g)) {
        Some(Kind::Games)
    } else if MODELS.iter().any(|m| name.eq_ignore_ascii_case(m)) {
        Some(Kind::Models)
    } else {
        None
    }
}

/// The kind of a file outside any such folder, from its extension.
pub fn file_kind(name: &str) -> Kind {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return Kind::Other;
    };
    if stem.is_empty() || ext.len() > 11 || !ext.is_ascii() {
        return Kind::Other;
    }
    let mut buf = [0u8; 11];
    let lower = &mut buf[..ext.len()];
    lower.copy_from_slice(ext.as_bytes());
    lower.make_ascii_lowercase();
    match &*lower {
        b"gguf" | b"safetensors" | b"ckpt" | b"pt" | b"pth" | b"onnx" | b"tflite" | b"mlmodel" | b"ggml" => Kind::Models,
        b"mp4" | b"mkv" | b"mov" | b"avi" | b"wmv" | b"webm" | b"m4v" | b"flv" | b"mpg" | b"mpeg" | b"m2ts" | b"mts" | b"3gp" => Kind::Media,
        b"jpg" | b"jpeg" | b"png" | b"heic" | b"heif" | b"gif" | b"webp" | b"bmp" | b"tif" | b"tiff" | b"psd" => Kind::Media,
        b"cr2" | b"cr3" | b"nef" | b"arw" | b"dng" | b"raf" | b"orf" | b"rw2" => Kind::Media,
        b"mp3" | b"flac" | b"wav" | b"m4a" | b"aac" | b"ogg" | b"opus" | b"wma" | b"aiff" => Kind::Media,
        _ => Kind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_are_case_insensitive() {
        assert_eq!(file_kind("holiday.MP4"), Kind::Media);
        assert_eq!(file_kind("llama-3.Q4_K_M.gguf"), Kind::Models);
        assert_eq!(file_kind("sd_xl_base.safetensors"), Kind::Models);
        assert_eq!(file_kind("setup.exe"), Kind::Other);
        assert_eq!(file_kind("README"), Kind::Other);
        assert_eq!(file_kind(".mp4"), Kind::Other);
    }

    #[test]
    fn library_folders_claim_their_contents() {
        assert_eq!(folder_kind("steamapps"), Some(Kind::Games));
        assert_eq!(folder_kind("Epic Games"), Some(Kind::Games));
        assert_eq!(folder_kind(".ollama"), Some(Kind::Models));
        assert_eq!(folder_kind("Documents"), None);
    }
}
