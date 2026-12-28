use std::fmt;

/// Por qué no salió una petición.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// La cortó quien la pidió.
    Cancelled,
    /// Pasó el límite de tiempo sin respuesta.
    Timeout,
    /// No se pudo conectar o se cortó la conexión.
    Connection(String),
    /// El servidor contestó con un error.
    Status(u16),
    /// Con un texto para el usuario; el número es la respuesta del servidor, si la hubo.
    Message(String, Option<u16>),
}

impl NetError {
    pub(crate) fn msg(text: impl Into<String>) -> Self {
        NetError::Message(text.into(), None)
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            NetError::Status(s) => Some(*s),
            NetError::Message(_, s) => *s,
            _ => None,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, NetError::Cancelled)
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::Cancelled => f.write_str("cancelado"),
            NetError::Timeout => f.write_str("el servidor no responde"),
            NetError::Connection(t) => f.write_str(t),
            NetError::Status(s) => write!(f, "el servidor respondió con el error {s}"),
            NetError::Message(t, _) => f.write_str(t),
        }
    }
}

impl std::error::Error for NetError {}

impl From<NetError> for std::io::Error {
    fn from(e: NetError) -> Self {
        // nunca Interrupted: read_exact y compañía lo reintentan sin fin
        let kind = match e {
            NetError::Timeout => std::io::ErrorKind::TimedOut,
            NetError::Cancelled => std::io::ErrorKind::ConnectionAborted,
            _ => std::io::ErrorKind::Other,
        };
        std::io::Error::new(kind, e)
    }
}
