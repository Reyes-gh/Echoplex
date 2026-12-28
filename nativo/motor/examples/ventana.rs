// ventana <trozo.xaml> <datos.json> <diccionarios…>: abre la ventana de verdad (asomando 2 px, sin activarla) y mide. ECHOPLEX_GRAFICOS=9|cpu fuerza el respaldo.
use motor::{arbol::*, ventana::*, xaml::leer}; use std::{cell::RefCell, rc::Rc, time::Instant};
use windows::Win32::{System::{ProcessStatus::*, Threading::*}, UI::WindowsAndMessaging::*};
struct M(RefCell<serde_json::Map<String, serde_json::Value>>); impl Modelo for M { fn dame(&self, p: &str) -> V { self.0.borrow().get(p).map_or(V::Nada, de) } fn pon(&self, p: &str, v: V) { self.0.borrow_mut().insert(p.into(), match v { V::Si(b) => b.into(), V::Num(n) => n.into(), v => (&*v.texto()).into() }); } }
struct L(Vec<V>); impl Lista for L { fn cuantos(&self) -> usize { self.0.len() } fn elemento(&self, i: usize) -> V { self.0[i].clone() } }
fn de(j: &serde_json::Value) -> V { use serde_json::Value::*; match j { Null => V::Nada, Bool(b) => V::Si(*b), Number(n) => V::Num(n.as_f64().unwrap()), String(s) => V::from(&**s), Array(v) => V::Lista(Rc::new(L(v.iter().map(de).collect()))), Object(m) => V::Modelo(Rc::new(M(RefCell::new(m.clone())))) } }
struct P(Rc<RefCell<Vec<String>>>); impl Programa for P { fn evento(&mut self, _v: &mut Ventana, _id: Id, que: &str, m: &str) { self.0.borrow_mut().push(format!("{que}={m}")); } }
fn mem() -> f64 { unsafe { let mut m = PROCESS_MEMORY_COUNTERS_EX::default(); let n = size_of_val(&m) as u32; GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, n).unwrap(); m.PrivateUsage as f64 / 1048576.0 } }
fn main() {
    let t0 = Instant::now(); let a: Vec<String> = std::env::args().skip(1).collect(); let raiz = std::env::var("RAIZ").unwrap(); let eventos = Rc::new(RefCell::new(vec![]));
    let bytes: Bytes = std::sync::Arc::new(move |k: &str| std::fs::read(format!("{raiz}/{}", k.split("component/").last()?)).ok().map(|b| b.into()));
    let (ancho, alto) = (1440, 900); let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } - ancho + 2;
    let v = Ventana::nueva("prueba", (x, 0, ancho, alto), WS_POPUP, false, bytes, |ar| {
        for f in &a[2..] { let d = leer(&std::fs::read_to_string(f).unwrap(), &mut ar.nombres).unwrap(); ar.carga_recursos(&d); }
        let n = Rc::new(leer(&std::fs::read_to_string(&a[0]).unwrap(), &mut ar.nombres).unwrap()); ar.crea(&n, None, Some(de(&serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap())))
    }, Box::new(P(eventos.clone()))).unwrap();
    let mut v = v.borrow_mut(); println!("{}: abierta en {:.0} ms, {:.0} MB", v.con_que(), t0.elapsed().as_secs_f64() * 1e3, mem());
    let mide = |v: &mut Ventana, n: usize, f: &mut dyn FnMut(&mut Ventana, usize)| { let mut t = vec![]; for i in 0..n { let t0 = Instant::now(); f(v, i); t.push(t0.elapsed().as_secs_f64() * 1e3); } t.sort_by(f64::total_cmp); (t[n / 2], t[n - 1]) };
    // el ratón paseando por la barra lateral y la de abajo
    let sitios = [(100.0, 80.0), (100.0, 360.0), (100.0, 456.0), (680.0, 850.0), (720.0, 850.0), (1100.0, 162.0), (1405.0, 162.0), (240.0, 803.0)];
    let r = mide(&mut v, 80, &mut |v, i| { let (x, y) = sitios[i % 8]; if v.raton(x, y) { v.pinta().unwrap(); } }); let z = v.ultima_zona; println!("pasar el ratón: {:.2} ms (peor {:.2}), última zona {:.0}×{:.0}", r.0, r.1, z.w, z.h);
    // ¿pintar por zonas da lo mismo que pintarlo todo?
    v.raton(100.0, 358.0); v.pinta().unwrap(); v.raton(680.0, 850.0); v.quiero_captura = true; v.pinta().unwrap(); let zonas = v.captura.take().unwrap(); v.a.cambia(); v.quiero_captura = true; v.pinta().unwrap(); let todo = v.captura.take().unwrap();
    println!("por zonas / entero: {} píxeles distintos", zonas.chunks(4).zip(todo.chunks(4)).filter(|(a, b)| a[..3] != b[..3]).count()); drop((zonas, todo));
    let r = mide(&mut v, 40, &mut |v, _| { v.a.cambia(); v.pinta().unwrap(); }); println!("recalcular y repintar todo: {:.2} ms (peor {:.2})", r.0, r.1);
    let r = mide(&mut v, 60, &mut |v, i| { v.tam = (1000 + (i as u32 * 37) % 440, 640 + (i as u32 * 23) % 260); v.pinta().unwrap(); }); println!("cambiar de tamaño: {:.2} ms (peor {:.2})", r.0, r.1); v.tam = (1440, 900); v.pinta().unwrap();
    v.raton(100.0, 298.0); v.boton(true); v.pinta().unwrap(); v.boton(false); v.pinta().unwrap(); v.raton(1144.0, 374.0); let antes = v.a.vivos(); v.boton(true); v.boton(false); v.pinta().unwrap(); println!("clics: {:?}, elementos {antes}", eventos.borrow());
    println!("tras todo eso: {:.0} MB", mem());
    v.suelta(); println!("escondida: {:.0} MB", mem()); let t = Instant::now(); v.pinta().unwrap(); println!("volver: {:.0} ms, {:.0} MB", t.elapsed().as_secs_f64() * 1e3, mem());
    for i in 0..6 { v.suelta(); let a = mem(); v.pinta().unwrap(); println!("vuelta {i}: escondida {a:.0} MB, a la vista {:.0} MB", mem()); }
}
