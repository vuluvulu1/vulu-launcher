#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Net(#[from] vulu_net::Error),
    #[error("disk hatası ({path}): {source}")]
    Io { path: String, source: std::io::Error },
    #[error("JSON okunamadı ({what}): {source}")]
    Json { what: String, source: serde_json::Error },
    #[error("sürüm bulunamadı: {0}")]
    UnknownVersion(String),
    #[error("bu Minecraft sürümü henüz desteklenmiyor (eski biçim: {0})")]
    LegacyUnsupported(&'static str),
    #[error("zip hatası ({path}): {source}")]
    Zip { path: String, source: zip::result::ZipError },
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io(path: &std::path::Path, source: std::io::Error) -> Error {
    Error::Io { path: path.display().to_string(), source }
}

/// Süreç başlatılamadı. Windows'un engellemesi (Akıllı Uygulama Denetimi 4551, grup ilkesi 1260, virüs koruması 225)
/// "disk hatası" yerine ne olduğunu ve ne yapılacağını söyler.
pub(crate) fn spawn_error(program: &std::path::Path, source: std::io::Error) -> Error {
    if matches!(source.raw_os_error(), Some(4551 | 1260 | 225)) {
        Error::Other(format!(
            "Windows bu dosyanın çalışmasını engelledi (Akıllı Uygulama Denetimi ya da virüs koruması): {}. \
             Windows Güvenliği → Uygulama ve tarayıcı denetimi'ne bak; virüs programın varsa vulu klasörünü istisnalara ekle.",
            program.display()
        ))
    } else {
        io(program, source)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_block_is_explained() {
        let e = super::spawn_error(std::path::Path::new("javaw.exe"), std::io::Error::from_raw_os_error(4551));
        assert!(e.to_string().contains("engelledi"));
        let e = super::spawn_error(std::path::Path::new("javaw.exe"), std::io::Error::from_raw_os_error(2));
        assert!(e.to_string().starts_with("disk hatası"));
    }
}
