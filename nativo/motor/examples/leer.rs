// Lee los XAML que se le den: cuántos nodos y cuánto tarda.
fn cuenta(n: &motor::xaml::Nodo) -> usize { use motor::xaml::Atr; 1 + n.hijos.iter().map(|n| cuenta(n)).sum::<usize>() + n.atrs.iter().map(|(_, a)| if let Atr::Nodos(v) = a { v.iter().map(|n| cuenta(n)).sum() } else { 0 }).sum::<usize>() }
fn main() {
    let mut n = motor::xaml::Nombres::default(); let mut total = 0.0;
    for f in std::env::args().skip(1) {
        let s = std::fs::read_to_string(&f).expect("no se puede leer"); let t = std::time::Instant::now();
        match motor::xaml::leer(&s, &mut n) { Ok(r) => { let ms = t.elapsed().as_secs_f64() * 1e3; total += ms; println!("{:>5} nodos {ms:>5.2} ms {}", cuenta(&r), f) } Err(e) => println!("FALLO {f}: {e}") }
    }
    println!("total {total:.2} ms, {} nombres distintos", n.len());
}
