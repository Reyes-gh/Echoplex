//! Los temas y sus colores. Los de Echoplex van a mano; los demás se generan a partir de fondo, barra lateral, texto, acento,
//! segundo color y favorito, con las mismas reglas: las capas son el mismo tono del fondo con más (o menos) luz, nunca gris.

use std::sync::OnceLock;

/// Cada color de la interfaz: su sitio en [`Tema::colores`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tono {
    Fondo, Lateral, Texto, Texto2, Texto3, TextoLateral, Linea, Encima, EncimaLateral, Elegido, Acento, AcentoEncima, AcentoSuave,
    SobreAcento, Tarjeta, BordeTarjeta, Emergente, BordeEmergente, Hueco, Entrada, Aviso, Favorita, Mensaje, TextoMensaje, Barra,
    BarraEncima, Pista, Reproducir, SobreReproducir, GrisFondo, GrisTexto, AzulFondo, AzulTexto, VerdeFondo, VerdeTexto,
    NaranjaFondo, NaranjaTexto, MoradoFondo, MoradoTexto, AmarilloFondo, AmarilloTexto, RosaFondo, RosaTexto,
}

pub const TONOS: usize = 43;
/// Las claves de esos colores en la versión C#, en el mismo orden.
pub const CLAVES: [&str; TONOS] = [
    "BgBrush", "SidebarBrush", "TextBrush", "Text2Brush", "Text3Brush", "SidebarTextBrush", "DividerBrush", "HoverBrush",
    "SidebarHoverBrush", "SelectedBrush", "AccentBrush", "AccentHoverBrush", "AccentSoftBrush", "OnAccentBrush", "CardBrush",
    "CardBorderBrush", "PopupBrush", "PopupBorderBrush", "PlaceholderBrush", "InputBrush", "CalloutBrush", "FavBrush", "ToastBrush",
    "ToastTextBrush", "ScrollThumbBrush", "ScrollThumbHoverBrush", "TrackBrush", "PlayCircleBrush", "OnPlayCircleBrush", "TagGrayBg",
    "TagGrayFg", "TagBlueBg", "TagBlueFg", "TagGreenBg", "TagGreenFg", "TagOrangeBg", "TagOrangeFg", "TagPurpleBg", "TagPurpleFg",
    "TagYellowBg", "TagYellowFg", "TagPinkBg", "TagPinkFg",
];

/// Las de «Más temas», en el orden en que salen (dentro de claros y de oscuros).
pub const FAMILIAS: [&str; 5] =
    ["Editores de código", "Naturaleza y ambientes", "Suaves y pastel", "Retro y videojuegos", "Intensos y alto contraste"];

/// Los colores son 0xRRGGBB. Fondo, lateral, texto y acento sirven también para la miniatura de Ajustes.
#[derive(Clone, Debug)]
pub struct Tema {
    pub clave: &'static str,
    pub nombre: &'static str,
    /// En [`FAMILIAS`]; `None` en los de Echoplex, que van arriba.
    pub familia: Option<u8>,
    pub oscuro: bool,
    /// Color de la barra de título de Windows.
    pub barra: u32,
    pub fondo: u32,
    pub lateral: u32,
    pub texto: u32,
    pub acento: u32,
    pub favorita: u32,
    pub segundo: u32,
    propios: Option<&'static [u32; TONOS]>,
}

const ECHOPLEX: [Tema; 5] = [
    Tema { clave: "light", nombre: "Claro", familia: None, oscuro: false, barra: 0xF7F7F5, fondo: 0xFFFFFF, lateral: 0xF7F7F5, texto: 0x37352F, acento: 0x2383E2, favorita: 0xE03E3E, segundo: 0xE03E3E, propios: Some(&[
        0xFFFFFF, 0xF7F7F5, 0x37352F, 0x787774, 0xA5A4A0, 0x5F5E5B, 0xEDEDEB, 0xF1F1EF, 0xEBEBE9, 0xE7E7E4, 0x2383E2,
        0x0B6BCB, 0xE9F2FB, 0xFFFFFF, 0xFFFFFF, 0xE9E9E7, 0xFFFFFF, 0xE3E2DF, 0xF1F1EF, 0xF4F4F2, 0xF7F7F5, 0xE03E3E,
        0x2F2E2B, 0xFFFFFF, 0xD9D8D4, 0xBDBCB7, 0xE3E2DF, 0x37352F, 0xFFFFFF, 0xE3E2E0, 0x32302C, 0xD3E5EF, 0x183347,
        0xDBEDDB, 0x1C3829, 0xFADEC9, 0x49290E, 0xE8DEEE, 0x412454, 0xFDECC8, 0x402C1B, 0xF5E0E9, 0x4C2337,
    ]) },
    Tema { clave: "dark", nombre: "Oscuro", familia: None, oscuro: true, barra: 0x202020, fondo: 0x191919, lateral: 0x202020, texto: 0xD4D4D4, acento: 0x2383E2, favorita: 0xE03E3E, segundo: 0xE03E3E, propios: Some(&[
        0x191919, 0x202020, 0xD4D4D4, 0x9B9B9B, 0x6F6F6F, 0xA3A3A3, 0x2B2B2B, 0x252525, 0x2C2C2C, 0x323232, 0x2383E2,
        0x3D94EA, 0x1C2A38, 0xFFFFFF, 0x202020, 0x2F2F2F, 0x252525, 0x373737, 0x2A2A2A, 0x262626, 0x202020, 0xFF6B6B,
        0xE6E6E6, 0x191919, 0x3A3A3A, 0x4E4E4E, 0x3A3A3A, 0xE6E6E6, 0x191919, 0x373737, 0xD4D4D4, 0x1F3A57, 0xD8E6F3,
        0x24402F, 0xD6EBDD, 0x5C3B1E, 0xF3DECB, 0x3E2C52, 0xE6DAF0, 0x56431F, 0xF3E6C8, 0x512A3D, 0xF1DAE5,
    ]) },
    Tema { clave: "truedark", nombre: "TRUE dark", familia: None, oscuro: true, barra: 0x000000, fondo: 0x000000, lateral: 0x050505, texto: 0xC8C8C8, acento: 0x8A8AFF, favorita: 0xE03E3E, segundo: 0xE03E3E, propios: Some(&[
        0x000000, 0x050505, 0xC8C8C8, 0x8A8A8A, 0x5A5A5A, 0x969696, 0x161616, 0x0E0E0E, 0x121212, 0x1A1A1A, 0x8A8AFF,
        0xA3A3FF, 0x12122A, 0x000000, 0x070707, 0x1A1A1A, 0x0B0B0B, 0x222222, 0x111111, 0x0D0D0D, 0x080808, 0xFF5C7A,
        0xD8D8D8, 0x000000, 0x222222, 0x333333, 0x262626, 0xD8D8D8, 0x000000, 0x1C1C1C, 0xC8C8C8, 0x10213A, 0xCFE0F5,
        0x102A1C, 0xCDEBD8, 0x33200C, 0xF3DBC4, 0x1E1438, 0xDED4F5, 0x30260C, 0xF3E5C0, 0x33142A, 0xF3D2E4,
    ]) },
    Tema { clave: "neon", nombre: "Neon night", familia: None, oscuro: true, barra: 0x0C0F1E, fondo: 0x080A16, lateral: 0x0C0F1E, texto: 0xDDE6FF, acento: 0x00E5FF, favorita: 0xE03E3E, segundo: 0xE03E3E, propios: Some(&[
        0x080A16, 0x0C0F1E, 0xDDE6FF, 0x8C98C4, 0x5A6490, 0xA3AEDB, 0x1A2040, 0x121733, 0x161C3D, 0x1D2552, 0x00E5FF,
        0x5CF0FF, 0x0A2A3A, 0x050714, 0x0E1226, 0x222A55, 0x10142B, 0x2A3366, 0x161B38, 0x10142B, 0x0E1226, 0xFF2BD6,
        0x00E5FF, 0x050714, 0x252D5C, 0x34407D, 0x252D5C, 0x00E5FF, 0x050714, 0x1D2345, 0xCBD5F5, 0x0A2F45, 0xB8F4FF,
        0x0A3530, 0xB8FFE9, 0x3A2410, 0xFFD9B0, 0x2A1650, 0xE2CCFF, 0x3A3410, 0xFFF3B0, 0x3D0E3A, 0xFFC2F3,
    ]) },
    Tema { clave: "retro", nombre: "80's retro", familia: None, oscuro: true, barra: 0x1F1030, fondo: 0x1A0D2B, lateral: 0x1F1030, texto: 0xFFE4C9, acento: 0xFF3C9E, favorita: 0xE03E3E, segundo: 0xE03E3E, propios: Some(&[
        0x1A0D2B, 0x1F1030, 0xFFE4C9, 0xC79BB5, 0x8C6488, 0xDDB4C8, 0x33194A, 0x2A1440, 0x2E1746, 0x3A1C55, 0xFF3C9E,
        0xFF6DB6, 0x3D1438, 0x1A0D2B, 0x22123A, 0x3E2160, 0x26143F, 0x4A2872, 0x2C1747, 0x24133B, 0x22123A, 0xFF8A3D,
        0xFF8A3D, 0x1A0D2B, 0x4A2872, 0x63359A, 0x4A2872, 0xFF8A3D, 0x1A0D2B, 0x33204A, 0xF2D8E6, 0x1E2A5C, 0xC9D8FF,
        0x123D3A, 0xB8FFE0, 0x4A2410, 0xFFD2A8, 0x3E1C6B, 0xE8CCFF, 0x4A3A10, 0xFFEBA8, 0x4F1440, 0xFFC4E6,
    ]) },
];

fn mas_temas() -> Vec<Tema> {
    vec![
        oscuro("dracula", "Dracula", 0, 0x282A36, 0xF8F8F2, 0xBD93F9, 0xFF79C6, 0xFF5555, true),
        oscuro("nord", "Nord", 0, 0x2E3440, 0xECEFF4, 0x88C0D0, 0xEBCB8B, 0xBF616A, true),
        claro("nordsnow", "Nord Snow", 0, 0xECEFF4, 0xE5E9F0, 0x2E3440, 0x5E81AC, 0x5E81AC, 0xBF616A),
        oscuro("onedark", "One Dark", 0, 0x282C34, 0xD7DAE0, 0x61AFEF, 0xC678DD, 0xE06C75, true),
        oscuro("monokai", "Monokai", 0, 0x272822, 0xF8F8F2, 0xA6E22E, 0xFD971F, 0xF92672, true),
        oscuro("solarizeddark", "Solarized Dark", 0, 0x002B36, 0xD2DBDB, 0x268BD2, 0xB58900, 0xDC322F, true),
        claro("solarizedlight", "Solarized Light", 0, 0xFDF6E3, 0xEEE8D5, 0x3B4F56, 0x268BD2, 0xCB4B16, 0xDC322F),
        oscuro("gruvboxdark", "Gruvbox Dark", 0, 0x2A2520, 0xEBDBB2, 0xFABD2F, 0xFE8019, 0xFB4934, true),
        claro("gruvboxlight", "Gruvbox Light", 0, 0xFBF1C7, 0xF2E5BC, 0x3C3836, 0xAF3A03, 0x076678, 0xCC241D),
        oscuro("tokyonight", "Tokyo Night", 0, 0x1A1B26, 0xC0CAF5, 0x7AA2F7, 0xBB9AF7, 0xF7768E, true),
        oscuro("mocha", "Catppuccin Mocha", 0, 0x1E1E2E, 0xCDD6F4, 0xCBA6F7, 0xF5C2E7, 0xF38BA8, true),
        claro("latte", "Catppuccin Latte", 0, 0xEFF1F5, 0xE6E9EF, 0x4C4F69, 0x8839EF, 0xEA76CB, 0xD20F39),
        oscuro("rosepine", "Rosé Pine", 0, 0x191724, 0xE0DEF4, 0xEBBCBA, 0xC4A7E7, 0xEB6F92, true),
        claro("rosepinedawn", "Rosé Pine Dawn", 0, 0xFAF4ED, 0xF2E9E1, 0x3E3A5E, 0xD7827E, 0x907AA9, 0xB4637A),
        oscuro("kanagawa", "Kanagawa", 0, 0x1F1F28, 0xDCD7BA, 0x7E9CD8, 0xFFA066, 0xE46876, true),
        oscuro("everforest", "Everforest", 0, 0x2D353B, 0xD3C6AA, 0xA7C080, 0xDBBC7F, 0xE67E80, true),
        oscuro("ayudark", "Ayu Dark", 0, 0x0B0E14, 0xD0CEC7, 0xE6B450, 0xFF8F40, 0xF07178, true),
        claro("ayulight", "Ayu Light", 0, 0xFCFCFC, 0xF3F4F5, 0x3D4247, 0xFF9940, 0x55B4D4, 0xF07171),
        oscuro("githubdark", "GitHub Dark", 0, 0x0D1117, 0xE6EDF3, 0x2F81F7, 0x3FB950, 0xF85149, true),
        claro("githublight", "GitHub Light", 0, 0xFFFFFF, 0xF6F8FA, 0x1F2328, 0x0969DA, 0x1A7F37, 0xCF222E),
        oscuro("palenight", "Palenight", 0, 0x292D3E, 0xC3C8E6, 0xC792EA, 0x82AAFF, 0xF07178, true),
        oscuro("nightowl", "Night Owl", 0, 0x011627, 0xD6DEEB, 0x82AAFF, 0xC792EA, 0xEF5350, true),
        oscuro("cobalt2", "Cobalt2", 0, 0x193549, 0xFFFFFF, 0xFFC600, 0xFF9D00, 0xFF628C, true),
        oscuro("frappe", "Catppuccin Frappé", 0, 0x303446, 0xC6D0F5, 0xCA9EE6, 0xF4B8E4, 0xE78284, true),
        oscuro("rosepinemoon", "Rosé Pine Moon", 0, 0x232136, 0xE0DEF4, 0xEA9A97, 0xC4A7E7, 0xEB6F92, true),
        oscuro("poimandres", "Poimandres", 0, 0x1B1E28, 0xE4F0FB, 0x5DE4C7, 0xADD7FF, 0xD0679D, true),
        oscuro("darcula", "Darcula", 0, 0x2B2B2B, 0xBBC6D3, 0xCC7832, 0x6897BB, 0xFF6B68, true),
        oscuro("shadesofpurple", "Shades of Purple", 0, 0x2D2B55, 0xFFFFFF, 0xFAD000, 0xA599E9, 0xEC3A37, true),
        oscuro("vesper", "Vesper", 0, 0x101010, 0xFFFFFF, 0xFFC799, 0x99FFE4, 0xFF8080, true),
        claro("onelight", "One Light", 0, 0xFAFAFA, 0xF0F0F1, 0x383A42, 0x4078F2, 0xA626A4, 0xE45649),
        claro("tokyoday", "Tokyo Night Day", 0, 0xE1E2E7, 0xD5D6DB, 0x343B58, 0x9854F1, 0x2E7DE9, 0xF52A65),
        claro("nightowllight", "Night Owl Light", 0, 0xFBFBFB, 0xF0F0F0, 0x403F53, 0x2AA298, 0x4876D6, 0xDE3D3B),
        claro("vitesselight", "Vitesse Light", 0, 0xFFFFFF, 0xF7F7F7, 0x393A34, 0x1C6B48, 0xB07D48, 0xAB5959),
        oscuro("forest", "Bosque", 1, 0x16211B, 0xDCEBE0, 0x5FBF7F, 0xE8C35A, 0xE0735F, true),
        oscuro("ocean", "Océano", 1, 0x0B1D2E, 0xD3E6F5, 0x3FB6E8, 0x5EF2D6, 0xFF6B6B, true),
        oscuro("aurora", "Aurora boreal", 1, 0x0B1A1E, 0xD6F2EE, 0x33E0A1, 0xB387FF, 0xFF5FA2, true),
        oscuro("sunset", "Atardecer", 1, 0x2A1A1F, 0xFBE3D6, 0xFF8A4C, 0xFF4D8D, 0xFF4D6D, true),
        oscuro("volcano", "Volcán", 1, 0x1A0F0E, 0xF2DCD6, 0xFF5A1F, 0xFFB020, 0xFF2E63, true),
        oscuro("midnight", "Medianoche", 1, 0x0F1224, 0xD8DCF0, 0x6C7BFF, 0xFF5C8A, 0xFF5C8A, true),
        oscuro("coffee", "Café", 1, 0x1E1714, 0xEADBCF, 0xC8925A, 0xE8B87A, 0xE06B5A, true),
        claro("sakura", "Sakura", 1, 0xFFF7F9, 0xFCEEF2, 0x3E2F35, 0xE26D95, 0xE26D95, 0xD6336C),
        claro("lavender", "Lavanda", 1, 0xF7F5FC, 0xEFEBF8, 0x302A48, 0x7C5CD6, 0x7C5CD6, 0xD6336C),
        claro("mint", "Menta", 1, 0xF4FBF7, 0xE9F5EE, 0x1E342A, 0x1FA870, 0x1FA870, 0xE0484F),
        claro("arctic", "Ártico", 1, 0xF5F9FC, 0xEAF1F7, 0x1A2C40, 0x2F8FD8, 0x2F8FD8, 0xE0484F),
        claro("desert", "Desierto", 1, 0xFAF3E8, 0xF2E7D5, 0x3F3122, 0xC8742F, 0xC8742F, 0xB83A2E),
        claro("paper", "Papel", 1, 0xF4ECD8, 0xEDE3CB, 0x382B1B, 0x9C6B30, 0x9C6B30, 0xB03A2E),
        oscuro("starrynight", "Noche estrellada", 1, 0x141B3D, 0xE3E8FF, 0xFFD166, 0x8EA7FF, 0xFF6B8B, true),
        oscuro("storm", "Tormenta", 1, 0x1F2630, 0xDCE3EE, 0x8AB4F8, 0xFDD663, 0xF28B82, true),
        oscuro("lake", "Lago", 1, 0x0F2A2E, 0xD5EEF0, 0x2EC4B6, 0xFFD166, 0xEF476F, true),
        claro("sky", "Cielo", 1, 0xF3F8FF, 0xE6F0FC, 0x1C2E45, 0x3A86FF, 0xFF9F1C, 0xE63946),
        claro("meadow", "Pradera", 1, 0xF6FAEF, 0xEAF2DC, 0x26331A, 0x5A9E2F, 0xE0A526, 0xD64545),
        claro("fog", "Niebla", 1, 0xF2F4F5, 0xE4E8EA, 0x2C3A42, 0x4F7C8A, 0x8E6C88, 0xC0392B),
        claro("autumn", "Otoño", 1, 0xFBF4EC, 0xF2E6D6, 0x3B2A1E, 0xC0582B, 0x8A9A3B, 0xB83A2E),
        claro("bubblegum", "Chicle", 2, 0xFFF7FB, 0xFCE8F2, 0x4A2F3E, 0xE05FA6, 0x5BB8E8, 0xE11D48),
        claro("peach", "Melocotón", 2, 0xFFF5EE, 0xFCE6D8, 0x45302A, 0xD9663F, 0xE0577D, 0xD64545),
        claro("vanilla", "Vainilla", 2, 0xFFFBF2, 0xFAF1DC, 0x3D3326, 0xB8741A, 0x6FAE9A, 0xD64545),
        claro("pistachio", "Pistacho", 2, 0xF6FBF1, 0xE9F4DE, 0x2F3B26, 0x5A9139, 0xE29A55, 0xD64545),
        claro("cloud", "Nube", 2, 0xF7F9FC, 0xECF1F8, 0x2B3440, 0x6C8FD0, 0xE68AA3, 0xE05A6E),
        oscuro("marshmallow", "Malvavisco", 2, 0x2A2333, 0xF2E9F7, 0xF2A7D8, 0xA7D8F2, 0xF27E9A, true),
        oscuro("synthwave", "Synthwave '84", 3, 0x262335, 0xF0EFF1, 0xFF7EDB, 0xFEDE5D, 0xFE4450, true),
        oscuro("cyberpunk", "Cyberpunk", 3, 0x0A0A12, 0xEAEAEA, 0xFCEE0A, 0x00F0FF, 0xFF003C, true),
        oscuro("matrix", "Matrix", 3, 0x000A00, 0x9CFFB0, 0x00FF41, 0x00FF41, 0xB6FF00, true),
        oscuro("amber", "Terminal ámbar", 3, 0x120B00, 0xFFC24D, 0xFFB000, 0xFF6A00, 0xFF6A00, true),
        oscuro("msdos", "MS-DOS", 3, 0x0000AA, 0xE0E0FF, 0xFFFF55, 0x55FFFF, 0xFF5555, false),
        oscuro("c64", "Commodore 64", 3, 0x3E31A2, 0xC4BFFF, 0xA0E0FF, 0xFFF07A, 0xFF8A8A, false),
        claro("gameboy", "Game Boy", 3, 0x9BBC0F, 0x8BAC0F, 0x0F380F, 0x306230, 0x0F380F, 0x0F380F),
        claro("win95", "Windows 95", 3, 0xC3C3C3, 0xB5B5B5, 0x111111, 0x000080, 0x000080, 0xAA0000),
        claro("vaporwave", "Vaporwave", 3, 0xFDF0FF, 0xF6E3FB, 0x3A2352, 0xFF71CE, 0x01B4E4, 0xFF71CE),
        oscuro("virtualboy", "Virtual Boy", 3, 0x1A0000, 0xFF8A8A, 0xFF2A2A, 0xFF6B6B, 0xFF2A2A, true),
        oscuro("snes", "Super Nintendo", 3, 0x24213D, 0xE8E6F5, 0xA59CE4, 0xE0533E, 0xE0533E, true),
        claro("winxp", "Windows XP", 3, 0xECE9D8, 0xD6DFF5, 0x1E1E1E, 0x245EDC, 0x3C9A3C, 0xE04343),
        claro("macos9", "Mac OS 9", 3, 0xE3E3E3, 0xD2D2D2, 0x111111, 0x5B5BC0, 0x3F7FBF, 0xCC3333),
        oscuro("musicgreen", "Verde música", 4, 0x121212, 0xEDEDED, 0x1DB954, 0x1DB954, 0x1DB954, true),
        oscuro("crimson", "Carmesí", 4, 0x16090B, 0xF3DADD, 0xE5173F, 0xFF7A45, 0xFF4D6D, true),
        oscuro("gold", "Oro", 4, 0x14110A, 0xEEE3C8, 0xD4AF37, 0xF5D77A, 0xE0674B, true),
        oscuro("hcdark", "Alto contraste", 4, 0x000000, 0xFFFFFF, 0xFFFF00, 0x00FFFF, 0xFF3B3B, true),
        claro("hclight", "Alto contraste claro", 4, 0xFFFFFF, 0xFFFFFF, 0x000000, 0x0000CC, 0x0000CC, 0xCC0000),
        oscuro("ultraviolet", "Ultravioleta", 4, 0x170A2B, 0xEFE6FF, 0x9D4EDD, 0xFF4FD8, 0xFF4D6D, true),
        claro("redink", "Tinta roja", 4, 0xFFFFFF, 0xF3F3F3, 0x111111, 0xD7263D, 0x1B1B1B, 0xD7263D),
    ]
}

/// Tema oscuro: el fondo se lleva a un negro profundo que conserva su matiz y la barra lateral es el mismo tono con un poco más de
/// luz. `hondo` = false deja el fondo tal cual (MS-DOS, C64).
#[allow(clippy::too_many_arguments)]
fn oscuro(clave: &'static str, nombre: &'static str, familia: u8, fondo: u32, texto: u32, acento: u32, segundo: u32, favorita: u32, hondo: bool) -> Tema {
    let (h, s, l) = a_hsl(fondo);
    let (s, l) = if hondo { ((s * 1.4).min(1.0), l.min(0.075 + (l - 0.075).max(0.0) * 0.3)) } else { (s, l) };
    let lateral = de_hsl(h, s.min(0.55), l + 0.025);
    Tema { clave, nombre, familia: Some(familia), oscuro: true, barra: lateral, fondo: de_hsl(h, s, l), lateral, texto, acento, favorita, segundo, propios: None }
}

#[allow(clippy::too_many_arguments)]
fn claro(clave: &'static str, nombre: &'static str, familia: u8, fondo: u32, lateral: u32, texto: u32, acento: u32, segundo: u32, favorita: u32) -> Tema {
    Tema { clave, nombre, familia: Some(familia), oscuro: false, barra: lateral, fondo, lateral, texto, acento, favorita, segundo, propios: None }
}

/// Todos, los de Echoplex primero.
pub fn todos() -> &'static [Tema] {
    static T: OnceLock<Vec<Tema>> = OnceLock::new();
    T.get_or_init(|| ECHOPLEX.into_iter().chain(mas_temas()).collect())
}

/// El de esa clave, o el claro si no existe.
pub fn tema(clave: &str) -> &'static Tema {
    todos().iter().find(|t| t.clave == clave).unwrap_or(&todos()[0])
}

/// Azul, verde, naranja, morado, amarillo y rosa de las etiquetas de formato: se mezclan con el fondo y el texto de cada tema.
const MATICES: [u32; 6] = [0x4A90E2, 0x4CAF7A, 0xF08A3C, 0x9B6DD6, 0xE6C23A, 0xE05C9A];
const BLANCO: u32 = 0xFFFFFF;

impl Tema {
    /// Los colores de la interfaz, en el orden de [`Tono`].
    pub fn colores(&self) -> [u32; TONOS] {
        self.propios.copied().unwrap_or_else(|| if self.oscuro { self.generar_oscuro() } else { self.generar_claro() })
    }

    fn generar_oscuro(&self) -> [u32; TONOS] {
        let (bg, t, ac, ac2) = (self.fondo, self.texto, self.acento, self.segundo);
        let (h, s, l) = a_hsl(bg);
        let ls = a_hsl(self.lateral).2;
        let sat = (s * 1.3).min(0.55); // capas algo más saturadas que el fondo, como en los temas hechos a mano
        let mas = |d: f64| de_hsl(h, sat, (l + d).min(0.9));
        // textos teñidos del tono del tema
        let t2 = mezclar(mezclar(t, de_hsl(h, s, 0.72), 0.4), bg, 0.22);
        let t3 = mezclar(mezclar(t, de_hsl(h, s, 0.6), 0.45), bg, 0.5);
        let mut c = [0; TONOS];
        c[..31].copy_from_slice(&[
            bg, self.lateral, t, t2, t3, mezclar(t, t2, 0.45), mas(0.075), mas(0.05), de_hsl(h, sat, (ls + 0.05).min(0.9)),
            mezclar(mas(0.11), ac, 0.06), ac, mezclar(ac, BLANCO, 0.22), mezclar(bg, ac, 0.18), sobre(ac, bg), mas(0.035), mas(0.12),
            mas(0.055), mas(0.16), mas(0.07), mas(0.045), mas(0.035), self.favorita, ac2, sobre(ac2, bg), mas(0.16), mas(0.25), mas(0.16),
            ac2, sobre(ac2, bg), mas(0.12), mezclar(t, t2, 0.2),
        ]);
        for (i, m) in MATICES.into_iter().enumerate() {
            c[31 + i * 2] = mezclar(bg, m, 0.3);
            c[32 + i * 2] = mezclar(t, m, 0.22);
        }
        c
    }

    fn generar_claro(&self) -> [u32; TONOS] {
        let (bg, t, ac, ac2) = (self.fondo, self.texto, self.acento, self.segundo);
        // el tono de las capas: el del fondo, o el de la barra lateral si el fondo es blanco puro
        let (hb, hs) = (a_hsl(bg), a_hsl(self.lateral));
        let (h, s) = if hb.1 >= hs.1 { (hb.0, hb.1) } else { (hs.0, hs.1) };
        let sat = s.min(0.45);
        let menos = |d: f64| de_hsl(h, sat, (hb.2 - d).max(0.05));
        let t2 = mezclar(mezclar(t, de_hsl(h, s.min(0.4), 0.3), 0.25), bg, 0.38);
        let t3 = mezclar(mezclar(t, de_hsl(h, s.min(0.4), 0.4), 0.3), bg, 0.58);
        let tinta = mezclar(t, 0, 0.4);
        let mut c = [0; TONOS];
        c[..31].copy_from_slice(&[
            bg, self.lateral, t, t2, t3, mezclar(t, t2, 0.5), menos(0.075), menos(0.055), de_hsl(h, sat, (hs.2 - 0.05).max(0.05)),
            mezclar(menos(0.1), ac, 0.06), ac, mezclar(ac, 0, 0.15), mezclar(bg, ac, 0.13), sobre(ac, tinta), mezclar(bg, BLANCO, 0.35),
            menos(0.095), mezclar(bg, BLANCO, 0.5), menos(0.13), menos(0.06), menos(0.04), self.lateral, self.favorita, t, bg, menos(0.17),
            menos(0.28), menos(0.13), ac2, sobre(ac2, tinta), menos(0.1), mezclar(t, 0, 0.2),
        ]);
        for (i, m) in MATICES.into_iter().enumerate() {
            c[31 + i * 2] = mezclar(bg, m, 0.22);
            c[32 + i * 2] = mezclar(m, 0, 0.6);
        }
        c
    }
}

// ---------- mezclas ----------

fn partes(c: u32) -> [f64; 3] {
    [(c >> 16 & 255) as f64, (c >> 8 & 255) as f64, (c & 255) as f64]
}

fn junto(c: [f64; 3]) -> u32 {
    c.into_iter().fold(0, |j, x| j << 8 | x.round_ties_even() as u8 as u32)
}

/// De `a` hacia `b` en la proporción `t` (0 = a, 1 = b).
pub fn mezclar(a: u32, b: u32, t: f64) -> u32 {
    let (a, b) = (partes(a), partes(b));
    junto([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t))
}

pub fn luminancia(c: u32) -> f64 {
    let [r, g, b] = partes(c).map(|v| {
        let s = v / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Texto que se lee sobre `c`: el oscuro indicado si el color es claro; si no, blanco.
pub fn sobre(c: u32, tinta: u32) -> u32 {
    if luminancia(c) > 0.3 { tinta } else { BLANCO }
}

pub fn a_hsl(c: u32) -> (f64, f64, f64) {
    let [r, g, b] = partes(c).map(|v| v / 255.0);
    let (max, min) = (r.max(g.max(b)), r.min(g.min(b)));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-9 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

pub fn de_hsl(h: f64, s: f64, l: f64) -> u32 {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hk = h / 360.0;
    let canal = |t: f64| {
        let t = if t < 0.0 { t + 1.0 } else { t };
        let t = if t > 1.0 { t - 1.0 } else { t };
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    junto([canal(hk + 1.0 / 3.0) * 255.0, canal(hk) * 255.0, canal(hk - 1.0 / 3.0) * 255.0])
}
