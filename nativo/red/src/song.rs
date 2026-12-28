/// Lo que estos servicios necesitan saber de una canción (el programa la copia de su biblioteca).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    /// Ruta en la biblioteca: la identifica (y de ella salen los nombres de las cachés).
    pub path: String,
    /// Título de las etiquetas (o el deducido del nombre del archivo).
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Artista del álbum de las etiquetas (vacío si no lo dicen).
    pub album_artist: String,
    /// Segundos.
    pub duration: Option<f64>,
    pub track_number: u32,
    /// Sus etiquetas ya se leyeron: hasta entonces, el título y el artista son provisionales.
    pub metadata_loaded: bool,
    /// Aún solo en OneDrive (el que sincroniza Windows), sin bajar.
    pub is_cloud: bool,
    /// Pulsaciones por minuto de las etiquetas (0 si no lo dicen).
    pub tag_bpm: u32,
}

impl Song {
    /// Artista principal, sin colaboraciones («feat.», «ft.»).
    pub fn primary_artist(&self) -> &str {
        primary_artist(&self.artist)
    }

    /// Nombre del archivo sin extensión.
    pub fn file_title(&self) -> &str {
        crate::text::file_stem(&self.path)
    }
}

pub fn primary_artist(artist: &str) -> &str {
    let mut a = artist;
    for sep in [" feat.", " feat ", " ft.", " ft ", " featuring ", " Feat.", " Ft.", " FEAT."] {
        if let Some(i) = a.find(sep).filter(|&i| i > 0) {
            a = &a[..i];
        }
    }
    a.trim().trim_end_matches(['(', '[']).trim()
}
