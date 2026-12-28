//! Rich Presence de Discord: «Escuchando a …» con la carátula, la canción, el artista, el álbum y la barra de progreso.

mod ipc;
mod presence;
mod upload;

pub use presence::{CoverBytes, DiscordPresence, NowPlaying, Show};
#[cfg(test)]
pub(crate) use presence::{Tuning, clean, fit};
#[cfg(test)]
pub(crate) use upload::{absolute_paths, discord_shows, excerpt, is_image_url, split_command, web_image_extension};
