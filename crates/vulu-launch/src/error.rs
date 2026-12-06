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
