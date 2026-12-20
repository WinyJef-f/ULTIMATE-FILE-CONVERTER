//! Typed errors shared by every front end (GUI, CLI, shell adapters).

use serde::Serialize;
use std::path::PathBuf;

/// Stable error kinds. The string form is part of the CLI JSON contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Unsupported,
    Disabled,
    InvalidInput,
    DependencyUnavailable,
    ResourceExhaustion,
    Permission,
    Cancelled,
    ValidationFailure,
    Io,
    Internal,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::Disabled => "disabled",
            ErrorKind::InvalidInput => "invalid_input",
            ErrorKind::DependencyUnavailable => "dependency_unavailable",
            ErrorKind::ResourceExhaustion => "resource_exhaustion",
            ErrorKind::Permission => "permission",
            ErrorKind::Cancelled => "cancelled",
            ErrorKind::ValidationFailure => "validation_failure",
            ErrorKind::Io => "io",
            ErrorKind::Internal => "internal",
        }
    }

    /// Process exit code used by the CLI for a failure of this kind.
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorKind::Unsupported => 3,
            ErrorKind::Disabled => 4,
            ErrorKind::InvalidInput => 5,
            ErrorKind::DependencyUnavailable => 6,
            ErrorKind::ResourceExhaustion => 7,
            ErrorKind::Permission => 8,
            ErrorKind::Cancelled => 130,
            ErrorKind::ValidationFailure => 9,
            ErrorKind::Io => 10,
            ErrorKind::Internal => 70,
        }
    }
}

#[derive(Debug, thiserror::Error, Clone)]
#[error("{kind:?}: {message}")]
pub struct UfcError {
    pub kind: ErrorKind,
    pub message: String,
}

impl Serialize for UfcError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("UfcError", 2)?;
        st.serialize_field("kind", self.kind.as_str())?;
        st.serialize_field("message", &self.message)?;
        st.end()
    }
}

pub type Result<T, E = UfcError> = std::result::Result<T, E>;

impl UfcError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    pub fn unsupported(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unsupported, m)
    }
    pub fn disabled(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::Disabled, m)
    }
    pub fn invalid(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidInput, m)
    }
    pub fn dependency(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::DependencyUnavailable, m)
    }
    pub fn resource(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::ResourceExhaustion, m)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "operation cancelled")
    }
    pub fn validation(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::ValidationFailure, m)
    }
    pub fn internal(m: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, m)
    }
    pub fn io_at(path: &std::path::Path, e: std::io::Error) -> Self {
        let kind = match e.kind() {
            std::io::ErrorKind::PermissionDenied => ErrorKind::Permission,
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                ErrorKind::ResourceExhaustion
            }
            std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData => {
                ErrorKind::InvalidInput
            }
            _ => ErrorKind::Io,
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.is_empty() {
            Self::new(kind, e.to_string())
        } else {
            Self::new(kind, format!("{name}: {e}"))
        }
    }
}

impl From<std::io::Error> for UfcError {
    fn from(e: std::io::Error) -> Self {
        UfcError::io_at(&PathBuf::new(), e)
    }
}

impl From<image::ImageError> for UfcError {
    fn from(e: image::ImageError) -> Self {
        use image::ImageError as E;
        match e {
            E::Limits(l) => UfcError::resource(format!("image exceeds safety limits: {l}")),
            E::Unsupported(u) => UfcError::unsupported(u.to_string()),
            E::Decoding(d) => UfcError::invalid(format!("could not decode image: {d}")),
            E::Encoding(en) => UfcError::internal(format!("image encoding failed: {en}")),
            E::IoError(io)
                if matches!(
                    io.kind(),
                    std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::InvalidData
                ) =>
            {
                UfcError::invalid(format!("image data is truncated or corrupt: {io}"))
            }
            E::IoError(io) => io.into(),
            E::Parameter(p) => UfcError::invalid(p.to_string()),
        }
    }
}

/// Formats a byte count with binary units, e.g. `8 MiB`, `1.5 GiB`.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v.fract() < 0.05 {
        format!("{} {}", v.round() as u64, UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
