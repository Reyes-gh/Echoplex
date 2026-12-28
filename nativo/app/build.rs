//! Prepara el diseño (los mismos XAML de la versión C#, sin comentarios ni lo que solo entiende WPF) y los recursos del .exe: icono, versión y manifiesto.
use std::{env, fs, path::Path};

const NS: &str = r#" xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" xmlns:local="clr-namespace:Echoplex;assembly=Echoplex" xmlns:vm="clr-namespace:Echoplex.ViewModels;assembly=Echoplex" xmlns:m="clr-namespace:Echoplex.Models;assembly=Echoplex""#;

fn limpio(ruta: &Path) -> String {
    println!("cargo:rerun-if-changed={}", ruta.display());
    let s = fs::read_to_string(ruta).unwrap_or_else(|e| panic!("{}: {e}", ruta.display()));
    let s = s.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut t = String::with_capacity(s.len());
    let mut r = &s[..];
    while let Some(i) = r.find("<!--") {
        t.push_str(&r[..i]);
        r = &r[i..];
        r = &r[r.find("-->").expect("comentario sin cerrar") + 3..];
    }
    t.push_str(r);
    for v in [" x:Shared=\"False\"", " x:Shared=\"True\""] {
        t = t.replace(v, "");
    }
    t.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Una ventana entera → una rejilla con sus recursos y su contenido.
fn ventana(ruta: &Path, atributos: &str) -> String {
    let s = limpio(ruta);
    let (rec, sigue) = match (s.find("<Window.Resources>"), s.find("</Window.Resources>")) {
        (Some(a), Some(b)) => (s[a + 18..b].to_owned(), b + 19),
        _ => (String::new(), s.find('>').unwrap() + 1),
    };
    let mut c = &s[sigue..s.rfind("</Window>").unwrap()];
    // lo que vaya suelto de la ventana (TaskbarItemInfo, Chrome…)
    while let Some(i) = c.trim_start().strip_prefix("<Window.") {
        let n = &i[..i.find(['>', ' ', '/']).unwrap()];
        let fin = format!("</Window.{n}>");
        c = &c[c.find(&fin).unwrap() + fin.len()..];
    }
    format!("<Grid{NS} {atributos} UseLayoutRounding=\"True\">\n<Grid.Resources>{rec}</Grid.Resources>\n{}\n</Grid>", c.trim())
}

/// El panel del volumen exacto. En C# lo rellena su código; aquí todo sale de un modelo (`Volumen`), también lo que se crea a mano.
fn volumen(raiz: &Path) -> String {
    let s = limpio(&raiz.join("VolumePanel.xaml"));
    let (a, b) = (s.find("<UserControl.Resources>").unwrap(), s.find("</UserControl.Resources>").unwrap());
    let rec = s[a + 23..b].replace("local:RangeOption", "Button");
    let mut c = s[b + 24..s.rfind("</UserControl>").unwrap()].to_owned();
    let pon = |c: &mut String, que: &str, con: &str| {
        assert!(c.matches(que).count() == 1, "{que}");
        *c = c.replacen(que, con, 1);
    };
    let raya = |t: &str, m: &str| format!(r#"<TextBlock Text="{t}" Margin="{m}" VerticalAlignment="Center" FontSize="13.5" Foreground="{{DynamicResource Text3Brush}}"/>"#);
    let tramos: Vec<_> = ["5", "10", "25", "50", "100"].iter().enumerate().map(|(i, x)| format!(r#"<Button Style="{{StaticResource RangeTab}}" Content="0–{x}" Tag="{i}" IsChecked="{{Binding Es{i}}}" IsAvailable="{{Binding Cabe{i}}}" ToolTip="{{Binding Tip{i}}}" Click="Vol_Range"/>"#)).collect();
    pon(&mut c, "<StackPanel x:Name=\"RangePanel\" Orientation=\"Horizontal\" Margin=\"0,0,0,12\" />", &format!("<StackPanel Orientation=\"Horizontal\" Margin=\"0,0,0,12\">{}{}</StackPanel>", tramos.join(&raya("|", "9,0,9,3")), raya("%", "4,0,0,3")));
    let marcas: String = (0..=10).map(|i| { let m = i % 5 == 0; format!(r#"<Rectangle Width="1" Height="{}" Opacity="{}" Fill="{{DynamicResource Text3Brush}}" Canvas.Left="{}" Canvas.Top="22"/>"#, if m { 8 } else { 4 }, if m { 0.8 } else { 0.5 }, 9.5 + 30.0 * i as f64) }).collect();
    pon(&mut c, "<Canvas x:Name=\"Ticks\" IsHitTestVisible=\"False\" />", &format!("<Canvas IsHitTestVisible=\"False\">{marcas}</Canvas>"));
    // arrastrar por toda la barra: un tirador transparente encima
    let i = c.find("<Grid x:Name=\"Track\"").unwrap();
    let f = i + c[i..].find('>').unwrap() + 1;
    c.replace_range(i..f, "<Grid Height=\"30\" Cursor=\"Hand\">");
    let f = i + c[i..].find("</Grid>").unwrap();
    c.insert_str(f, r##"<Thumb x:Name="VolTrack" Cursor="Hand" Focusable="False" DragStarted="Vol_Drag" DragDelta="Vol_Drag"><Thumb.Template><ControlTemplate TargetType="Thumb"><Border Background="#01FFFFFF"/></ControlTemplate></Thumb.Template></Thumb>"##);
    for (que, con) in [("x:Name=\"DbText\"", "Text=\"{Binding Db}\""), ("x:Name=\"PercentRun\"", "Text=\"{Binding Tanto, Mode=OneWay}\""), ("HorizontalAlignment=\"Left\" Width=\"0\"", "HorizontalAlignment=\"Left\" Width=\"{Binding Lleno}\""), ("x:Name=\"Fill\" ", ""), ("x:Name=\"Thumb\"", "Margin=\"{Binding Sitio}\""),
        ("x:Name=\"MinLabel\" ", ""), ("x:Name=\"MidLabel\"", "Text=\"{Binding Medio}\""), ("x:Name=\"MaxLabel\"", "Text=\"{Binding Fin}\""), ("x:Name=\"HintText\"", "Text=\"{Binding Pista}\""),
        ("x:Name=\"ExactBox\"", "x:Name=\"VolExacto\" Text=\"{Binding Exacto, Mode=TwoWay, UpdateSourceTrigger=PropertyChanged}\""), (" KeyDown=\"ExactBox_KeyDown\" LostKeyboardFocus=\"ExactBox_LostFocus\"", ""),
        ("<TextBlock VerticalAlignment=\"Bottom\">", r#"<TextBlock VerticalAlignment="Bottom"><TextBlock.Style><Style TargetType="TextBlock"><Setter Property="Foreground" Value="{DynamicResource TextBrush}"/><Style.Triggers><DataTrigger Binding="{Binding Mudo}" Value="True"><Setter Property="Foreground" Value="{DynamicResource Text3Brush}"/></DataTrigger></Style.Triggers></Style></TextBlock.Style>"#)] {
        pon(&mut c, que, con);
    }
    let c = c.replace("Step_Click", "Vol_Step");
    format!(r#"<Grid x:Name="VolumeAdvanced" Width="320" DataContext="{{Binding Volumen}}" Background="Transparent" PreviewMouseWheel="Vol_Wheel"><Grid.Resources>{rec}</Grid.Resources>{c}</Grid>"#)
}

/// La ventana de playlist inteligente, enlazada al modelo `Reglas` (en C# la rellena su código). Con barra si no cabe en la principal.
fn inteligente(raiz: &Path) -> String {
    let mut s = ventana(&raiz.join("SmartPlaylistWindow.xaml"), r##"x:Name="SmartHost" Grid.RowSpan="99" Grid.ColumnSpan="99" Background="#01000000""##);
    let mut pon = |que: &str, con: &str| {
        assert!(s.matches(que).count() == 1, "{que}");
        s = s.replacen(que, con, 1);
    };
    pon("<Grid Margin=\"24\">", "<ScrollViewer VerticalScrollBarVisibility=\"Auto\" HorizontalScrollBarVisibility=\"Disabled\"><Grid x:Name=\"SmartCard\" Width=\"572\" Margin=\"24\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\" RenderTransformOrigin=\"0.5,0.5\">");
    pon(" MouseLeftButtonDown=\"Header_MouseDown\"", "");
    pon("x:Name=\"TitleText\" Text=\"Nueva playlist inteligente\"", "Text=\"{Binding Titulo}\"");
    pon("x:Name=\"NameBox\"", "x:Name=\"SmartName\" Text=\"{Binding Nombre, Mode=TwoWay, UpdateSourceTrigger=PropertyChanged}\"");
    for (n, de) in [("ScopeAll", "all"), ("ScopeArtist", "artist"), ("ScopeGenre", "genre"), ("ScopeFolder", "folder")] {
        pon(&format!("x:Name=\"{n}\""), &format!("IsChecked=\"{{Binding De_{de}, Mode=TwoWay}}\""));
    }
    for (n, de) in [("OrderPlays", "plays"), ("OrderLeast", "least"), ("OrderRecent", "recent"), ("OrderAdded", "added"), ("OrderRandom", "random"), ("OrderAlbum", "album")] {
        pon(&format!("x:Name=\"{n}\""), &format!("IsChecked=\"{{Binding Orden_{de}, Mode=TwoWay}}\""));
    }
    for n in ["FavOnly", "NotPlayedOn", "MinPlaysOn", "AddedOn", "YearsOn"] {
        pon(&format!("x:Name=\"{n}\""), &format!("IsChecked=\"{{Binding {n}, Mode=TwoWay}}\""));
    }
    for (n, x) in [("NotPlayedBox", "30"), ("MinPlaysBox", "5"), ("AddedBox", "30"), ("YearFromBox", "2000"), ("YearToBox", "2010"), ("LimitBox", "50")] {
        pon(&format!("x:Name=\"{n}\" Style=\"{{StaticResource NumberBox}}\" Text=\"{x}\""), &format!("Style=\"{{StaticResource NumberBox}}\" Text=\"{{Binding {n}, Mode=TwoWay, UpdateSourceTrigger=PropertyChanged}}\""));
    }
    pon("x:Name=\"ScopeValuePanel\" Visibility=\"Collapsed\"", "Visibility=\"{Binding VeCual}\"");
    pon("x:Name=\"ScopeBox\"", "x:Name=\"SmartScope\" Text=\"{Binding Cual, Mode=TwoWay, UpdateSourceTrigger=PropertyChanged}\"");
    pon("<WrapPanel x:Name=\"Suggestions\" Margin=\"0,8,0,0\" />", r#"<ItemsControl Margin="0,8,0,0" ItemsSource="{Binding Sugerencias}"><ItemsControl.ItemsPanel><ItemsPanelTemplate><WrapPanel/></ItemsPanelTemplate></ItemsControl.ItemsPanel><ItemsControl.ItemTemplate><DataTemplate><Button Style="{StaticResource SecondaryButton}" Content="{Binding Texto}" ToolTip="{Binding Entero}" FontSize="12" Margin="0,0,6,6" Padding="10,3,10,3" Click="Smart_Pick"/></DataTemplate></ItemsControl.ItemTemplate></ItemsControl>"#);
    pon("\"Cancel_Click\"", "\"Smart_Cancel\"");
    pon("\"Ok_Click\"", "\"Smart_Ok\"");
    pon("x:Name=\"OkButton\"", "");
    pon("Content=\"Crear\"", "Content=\"{Binding Boton}\"");
    pon("x:Name=\"PreviewText\"", "Text=\"{Binding Saldria}\"");
    for (x, cuantos) in [(" Checked=\"Scope_Checked\"", 4), (" Checked=\"Changed\"", 6), (" Click=\"Changed\"", 5), (" TextChanged=\"Changed\"", 6), (" TextChanged=\"ScopeBox_TextChanged\"", 1)] {
        assert!(s.matches(x).count() == cuantos, "{x}");
        s = s.replace(x, "");
    }
    let f = s.rfind("</Grid>").unwrap();
    s.insert_str(f, "</ScrollViewer>");
    s
}

fn recurso(v: &mut Vec<u8>, tipo: u16, nombre: u16, datos: &[u8]) {
    v.extend((datos.len() as u32).to_le_bytes());
    v.extend(32u32.to_le_bytes());
    for x in [0xffff, tipo, 0xffff, nombre] {
        v.extend(x.to_le_bytes());
    }
    v.extend([0; 4]);
    v.extend(0x1030u16.to_le_bytes());
    v.extend(0x0409u16.to_le_bytes());
    v.extend([0; 8]);
    v.extend(datos);
    while v.len() % 4 != 0 {
        v.push(0);
    }
}

fn version(n: [u16; 4], textos: &[(&str, &str)]) -> Vec<u8> {
    fn bloque(clave: &str, valor: &[u8], largo: usize, texto: bool, hijos: &[Vec<u8>]) -> Vec<u8> {
        let mut v = vec![0; 2];
        v.extend((largo as u16).to_le_bytes());
        v.extend((texto as u16).to_le_bytes());
        v.extend(clave.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        while v.len() % 4 != 0 { v.push(0); }
        v.extend(valor);
        for h in hijos {
            while v.len() % 4 != 0 { v.push(0); }
            v.extend(h);
        }
        let n = v.len() as u16;
        v[..2].copy_from_slice(&n.to_le_bytes());
        v
    }
    let mut f = Vec::new();
    let (a, b) = ((n[0] as u32) << 16 | n[1] as u32, (n[2] as u32) << 16 | n[3] as u32);
    for x in [0xFEEF04BDu32, 0x10000, a, b, a, b, 0x3f, 0, 0x40004, 1, 0, 0, 0] {
        f.extend(x.to_le_bytes());
    }
    let t: Vec<_> = textos.iter().map(|(k, v)| {
        let u: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        bloque(k, &u, u.len() / 2, true, &[])
    }).collect();
    let tabla = bloque("040904B0", &[], 0, true, &t);
    let var = bloque("Translation", &[0x09, 0x04, 0xb0, 0x04], 4, false, &[]);
    bloque("VS_VERSION_INFO", &f, f.len(), false, &[bloque("StringFileInfo", &[], 0, true, &[tabla]), bloque("VarFileInfo", &[], 0, true, &[var])])
}

fn main() {
    let sale = env::var("OUT_DIR").unwrap();
    let sale = Path::new(&sale);
    let raiz = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let fondo = r#"Background="{DynamicResource BgBrush}" TextElement.Foreground="{DynamicResource TextBrush}" TextElement.FontFamily="{StaticResource UiFont}" TextElement.FontSize="14""#;
    // los diálogos van dentro de la ventana, encima de todo: en C# eran otra ventana, transparente y centrada sobre esta
    let d = limpio(&raiz.join("DialogWindow.xaml"));
    let dialogo = &d[d.find('>').unwrap() + 1..d.rfind("</Window>").unwrap()];
    let p = ventana(&raiz.join("MainWindow.xaml"), fondo);
    // en C# estos botones se cambian de sitio (de la barra a su menú) cuando no caben; aquí están en los dos y se enseña el que toque
    let i = p.find("<StackPanel x:Name=\"PlayerExtras\"").expect("PlayerExtras");
    let f = i + p[i..].find("</StackPanel>").unwrap() + "</StackPanel>".len();
    let extras = p[i..f].replace("x:Name=\"PlayerExtras\"", "x:Name=\"PlayerExtrasPopup\"");
    let h = p.find("<Border x:Name=\"ExtrasPopupHost\"").expect("ExtrasPopupHost");
    let h = h + p[h..].find("/>").unwrap();
    let mut p = format!("{}>{extras}</Border>{}", &p[..h], &p[h + 2..]);
    for (que, con) in [("x:Name=\"PlayerExtras\"", "SizeChanged=\"PlayerExtras_SizeChanged\" x:Name=\"PlayerExtras\""), ("<StackPanel x:Name=\"PlayerRight\"", "<StackPanel SizeChanged=\"PlayerExtras_SizeChanged\" x:Name=\"PlayerRight\""),
        ("<Border x:Name=\"RightPanel\"", "<Border SizeChanged=\"RightPanel_SizeChanged\" x:Name=\"RightPanel\""),
        // en C#, la rueda del volumen se engancha desde el código
        ("<Popup x:Name=\"VolumePopup\"", "<Popup Closed=\"Vol_Closed\" x:Name=\"VolumePopup\""),
        ("<Slider x:Name=\"VolumeSlider\"", "<Slider PreviewMouseWheel=\"Volume_Wheel\" x:Name=\"VolumeSlider\""), ("<StackPanel x:Name=\"FullVolume\"", "<StackPanel PreviewMouseWheel=\"Volume_Wheel\" x:Name=\"FullVolume\"")] {
        assert!(p.matches(que).count() == 1, "{que}");
        p = p.replacen(que, con, 1);
    }
    let v = p.find("<local:VolumePanel").expect("VolumePanel");
    let f = v + p[v..].find("/>").unwrap() + 2;
    let p = format!("{}{}{}", &p[..v], volumen(&raiz), &p[f..]);
    let p = p.strip_suffix("</Grid>").unwrap();
    fs::write(sale.join("principal.xaml"), format!("{p}<Grid x:Name=\"SettingsHost\" Background=\"#01000000\" Visibility=\"Collapsed\" MouseLeftButtonDown=\"Opc_Fuera\" MouseRightButtonDown=\"Opc_Fuera\"/><Grid x:Name=\"DialogHost\" Background=\"#01000000\" Visibility=\"Collapsed\"><Grid x:Name=\"DialogCard\" HorizontalAlignment=\"Center\" VerticalAlignment=\"Center\" RenderTransformOrigin=\"0.5,0.5\">{dialogo}</Grid></Grid>\n</Grid>")).unwrap();
    let mut m = ventana(&raiz.join("MiniPlayerWindow.xaml"), &format!("{} Closed=\"Mini_Closed\" PreviewMouseWheel=\"Mini_Wheel\"", fondo.replace("{DynamicResource BgBrush}", "Transparent"))).replace("\"Grip_", "\"MiniGrip_").replace(" MouseLeftButtonDown=\"Drag\"", "");
    for (b, c) in [("Expand_Click", "Mini_Closed"), ("Close_Click", "Mini_Closed"), ("\"Play_Click", "\"PlayPause_Click"), ("Prev_Click", "Previous_Click"), ("Fav_Click", "CurrentHeart_Click")] { m = m.replace(b, c); }
    fs::write(sale.join("mini.xaml"), m).unwrap();
    fs::write(sale.join("inteligente.xaml"), inteligente(&raiz)).unwrap();
    // Ajustes: en C# otra ventana; aquí se crea al abrirla dentro de SettingsHost. Sus manejadores llevan `Aj_` delante para no chocar con los de la principal
    let mut a = ventana(&raiz.join("SettingsWindow.xaml"), r#"x:Name="SettingsRoot" TextElement.Foreground="{DynamicResource TextBrush}" TextElement.FontFamily="{StaticResource UiFont}" TextElement.FontSize="14""#);
    for que in ["Click", "Checked", "KeyDown", "PreviewKeyDown", "GotKeyboardFocus", "LostKeyboardFocus", "MouseDoubleClick", "MouseLeave", "MouseLeftButtonDown", "PreviewMouseDown", "PreviewMouseLeftButtonDown", "PreviewMouseWheel", "ScrollChanged", "SizeChanged", "Handler"] {
        for antes in [' ', '\n'] {
            a = a.replace(&format!("{antes}{que}=\""), &format!("{antes}{que}=\"Aj_"));
        }
    }
    // lo que en C# se engancha desde el código
    for (que, con) in [("x:Name=\"ContentScroll\"", "SizeChanged=\"Aj_Hueco\" PreviewMouseWheel=\"Aj_Rueda\""), ("x:Name=\"ContentPanel\"", "SizeChanged=\"Aj_Hueco\""), ("x:Name=\"EqCurveCanvas\"", "SizeChanged=\"Aj_Curva\""), ("x:Name=\"FolderList\"", "ItemsSource=\"{Binding MusicFolders}\""), ("x:Name=\"OnlineList\"", "ItemsSource=\"{Binding OnlineFolders}\""), ("x:Name=\"NoFolders\"", "Visibility=\"{Binding MusicFolders, Converter={StaticResource NullVis}, ConverterParameter=invert}\"")] {
        assert!(a.matches(que).count() == 1, "{que}");
        a = a.replacen(que, &format!("{con} {que}"), 1);
    }
    // el QR se dibuja: ni imagen ni archivo
    let (i, f) = { let i = a.find("<Image x:Name=\"RemoteQrImage\"").expect("RemoteQrImage"); (i, i + a[i..].find("/>").unwrap() + 2) };
    a.replace_range(i..f, "<Grid x:Name=\"RemoteQrBox\" Width=\"220\" Height=\"220\"/>");
    fs::write(sale.join("ajustes.xaml"), a).unwrap();
    // las novedades de esta versión, si están escritas
    let notas = raiz.join(format!(".github/notas/{}.md", env::var("CARGO_PKG_VERSION").unwrap()));
    println!("cargo:rerun-if-changed={}", notas.display());
    fs::write(sale.join("notas.md"), fs::read_to_string(notas).unwrap_or_default()).unwrap();
    fs::write(sale.join("tema.xaml"), limpio(&raiz.join("Themes/Theme.xaml"))).unwrap();

    let ico = raiz.join("Assets/echoplex.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let i = fs::read(&ico).unwrap();
    let n = u16::from_le_bytes([i[4], i[5]]) as usize;
    let mut v = Vec::new();
    v.extend([0, 0, 0, 0, 32, 0, 0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0]);
    v.extend([0; 16]);
    let mut grupo = i[..6].to_vec();
    for k in 0..n {
        let e = &i[6 + k * 16..22 + k * 16];
        let (l, d) = (u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize, u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize);
        recurso(&mut v, 3, k as u16 + 1, &i[d..d + l]);
        grupo.extend(&e[..12]);
        grupo.extend((k as u16 + 1).to_le_bytes());
    }
    recurso(&mut v, 14, 1, &grupo);
    let ver = env::var("CARGO_PKG_VERSION").unwrap();
    let p: Vec<u16> = ver.split('.').map(|x| x.parse().unwrap()).collect();
    let cuatro = format!("{ver}.0");
    recurso(&mut v, 16, 1, &version([p[0], p[1], p[2], 0], &[("CompanyName", "Echoplex"), ("FileDescription", "Echoplex"), ("FileVersion", &cuatro), ("InternalName", "Echoplex"), ("OriginalFilename", "Echoplex.exe"), ("ProductName", "Echoplex"), ("ProductVersion", &ver)]));
    recurso(&mut v, 24, 1, include_bytes!("echoplex.manifest"));
    let r = sale.join("echoplex.res");
    fs::write(&r, v).unwrap();
    println!("cargo:rustc-link-arg-bins={}", r.display());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=echoplex.manifest");
}
