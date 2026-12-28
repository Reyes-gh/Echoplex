//! Compara este crate con lo que volcó la versión C# (consola «oro»). `comparar <parte> <json de C#> [carpeta]`

use serde_json::{Value, json};

mod partes;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [parte, oro, resto @ ..] = a.as_slice() else { return eprintln!("comparar <parte> <json de C#> [carpeta]") };
    let oro: Value = std::fs::read(oro).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!(null));
    let mio = partes::calcular(parte, &oro, resto);
    let mut n = 0;
    let mut dif = 0;
    comparar("", &oro, &mio, &mut n, &mut dif);
    println!("{parte}: {n} valores comparados, {dif} diferencias");
    std::process::exit((dif > 0) as i32);
}

fn comparar(donde: &str, c: &Value, r: &Value, n: &mut usize, dif: &mut usize) {
    match (c, r) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in a {
                comparar(&format!("{donde}/{k}"), v, b.get(k).unwrap_or(&Value::Null), n, dif);
            }
            for (k, v) in b.iter().filter(|(k, _)| !a.contains_key(*k)) {
                comparar(&format!("{donde}/{k}"), &Value::Null, v, n, dif);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                comparar(&format!("{donde}[{i}]"), x, y, n, dif);
            }
        }
        _ => {
            *n += 1;
            let igual = c == r || matches!((c.as_f64(), r.as_f64()), (Some(x), Some(y)) if (x - y).abs() <= 1e-9 * x.abs().max(1.0));
            if !igual {
                *dif += 1;
                if *dif <= 5000 {
                    let corto = |v: &Value| v.to_string().chars().take(150).collect::<String>();
                    println!("{donde}\n   C#   {}\n   Rust {}", corto(c), corto(r));
                }
            }
        }
    }
}
