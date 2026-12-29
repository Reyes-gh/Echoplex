//! Todo lo de Echoplex que habla con internet (y con Discord, que va por una tubería de Windows).
//!
//! Nada de motores asíncronos: cada función espera en el hilo que la llama, con un [`Cancel`] para cortarla desde otro.
//! Los pocos hilos propios (la descarga de lo que suena, lo pendiente de Last.fm, Discord) solo existen mientras hacen
//! falta y duermen el resto del tiempo.

mod bpm;
pub mod cancel;
mod covers;
pub mod discord;
mod error;
pub mod http;
pub mod httplite;
mod scrobbler;
mod song;
mod tables;
pub mod tailscale;
mod image;
pub mod library;
mod log;
mod lyrics;
mod net;
mod onedrive;
mod process;
pub mod remote;
pub mod text;
mod time;
mod update;
pub mod url;
mod zip;

pub use bpm::{BpmLibrary, OnlineBpmService};
pub use cancel::{Cancel, CancelReg};
pub use covers::OnlineCovers;
pub use discord::DiscordPresence;
pub use error::NetError;
pub use library::{OnlineEntry, OnlineIndex, OnlineLibrary, OnlineSource};
pub use log::OnlineLog;
pub use lyrics::{Entry, OnlineLyrics, OnlineLyricsService};
pub use net::{Config, Net, REPOSITORY, Sites};
pub use scrobbler::{Accounts, LastFmSession, Listen, Quiet, Scrobbler, ScrobblerEvents, Service, lastfm_sign};
pub use song::{Song, primary_artist};
pub use remote::{DownloadedStream, OpenOptions, RemoteFile, RemoteFiles, RemoteStream, StreamControl};
pub use update::{ReleaseInfo, UpdateResult, UpdateService, UpdateState, Version};

#[cfg(test)]
mod pruebas;
