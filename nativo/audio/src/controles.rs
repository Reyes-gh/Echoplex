//! Los controles multimedia de Windows: el recuadro con la canción y la portada, las teclas multimedia y los botones de los
//! auriculares Bluetooth. Son opcionales: si algo falla, la música sigue.

use windows::core::{factory, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as B,
    SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop, BSOS_DEFAULT};
use windows::Win32::UI::Shell::SHCreateMemStream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Boton {
    Sonar,
    Pausar,
    Parar,
    Siguiente,
    Anterior,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EstadoControles {
    Sonando,
    Pausa,
}

pub struct Controles {
    smtc: SystemMediaTransportControls,
    aviso: Option<i64>,
}

impl Controles {
    /// Los de esa ventana (su HWND). Desde el hilo de la interfaz. None si este Windows no los tiene. `pulsado` llega desde un
    /// hilo de Windows.
    pub fn nuevos(ventana: isize, pulsado: impl Fn(Boton) + Send + Sync + 'static) -> Option<Self> {
        let crear = || -> windows::core::Result<Self> {
            let fabrica = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            let smtc: SystemMediaTransportControls = unsafe { fabrica.GetForWindow(HWND(ventana as *mut _))? };
            smtc.SetIsEnabled(true)?;
            // cada botón por su cuenta: que falte uno no quita los demás
            let _ = smtc.SetIsPlayEnabled(true);
            let _ = smtc.SetIsPauseEnabled(true);
            let _ = smtc.SetIsStopEnabled(true);
            let _ = smtc.SetIsNextEnabled(true);
            let _ = smtc.SetIsPreviousEnabled(true);
            let atender = TypedEventHandler::<SystemMediaTransportControls, SystemMediaTransportControlsButtonPressedEventArgs>::new(
                move |_, args| {
                    let boton = match args.ok()?.Button()? {
                        B::Play => Boton::Sonar,
                        B::Pause => Boton::Pausar,
                        B::Stop => Boton::Parar,
                        B::Next => Boton::Siguiente,
                        B::Previous => Boton::Anterior,
                        _ => return Ok(()),
                    };
                    pulsado(boton);
                    Ok(())
                },
            );
            let aviso = smtc.ButtonPressed(&atender).ok();
            Ok(Self { smtc, aviso })
        };
        if ventana == 0 {
            return None;
        }
        crear().ok()
    }

    pub fn estado(&self, e: EstadoControles) {
        let _ = self.smtc.SetPlaybackStatus(match e {
            EstadoControles::Sonando => MediaPlaybackStatus::Playing,
            EstadoControles::Pausa => MediaPlaybackStatus::Paused,
        });
    }

    /// Título, artista, álbum y portada (los bytes de una imagen).
    pub fn cancion(&self, titulo: &str, artista: &str, album: &str, portada: Option<&[u8]>) {
        let poner = || -> windows::core::Result<()> {
            let u = self.smtc.DisplayUpdater()?;
            u.ClearAll()?;
            u.SetType(MediaPlaybackType::Music)?;
            let m = u.MusicProperties()?;
            m.SetTitle(&HSTRING::from(titulo))?;
            m.SetArtist(&HSTRING::from(artista))?;
            let _ = m.SetAlbumTitle(&HSTRING::from(album));
            if let Some(bytes) = portada.filter(|b| !b.is_empty()) {
                let _ = imagen(bytes).and_then(|r| u.SetThumbnail(&r));
            }
            u.Update()
        };
        let _ = poner();
    }
}

fn imagen(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
    unsafe {
        let memoria = SHCreateMemStream(Some(bytes)).ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
        let flujo: IRandomAccessStream = CreateRandomAccessStreamOverStream(&memoria, BSOS_DEFAULT)?;
        RandomAccessStreamReference::CreateFromStream(&flujo)
    }
}

impl Drop for Controles {
    fn drop(&mut self) {
        if let Some(t) = self.aviso {
            let _ = self.smtc.RemoveButtonPressed(t);
        }
    }
}
