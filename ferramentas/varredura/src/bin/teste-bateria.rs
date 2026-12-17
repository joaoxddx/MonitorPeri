//! MonitorPeri - teste de leitura de bateria
//!
//! Mouses Attack Shark (1D57): só escuta. Os mouses mandam sozinhos a mensagem
//!   03 xx 40 <estado> <nível>, sem o app pedir nada.
//! Teclado Aula F87 (3554:FA09): manda a pergunta de status 0x05 no canal 0xFF02
//!   (relatório 0x13) e lê a resposta 0x0A, onde o 6º byte é a bateria.
//! Headset Havit (040B:0897): só escuta o canal 0xF100 para ver o que chega.

use std::fmt::Write as _;
use std::io;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

const SEGUNDOS: u64 = 60;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

struct Canal {
    nome: String,
    vid: u16,
    page: u16,
    dev: HidDevice,
}

fn pergunta_teclado() -> [u8; 20] {
    let mut f = [0u8; 20];
    f[0] = 0x13;
    f[1] = 0x05;
    f[2] = 0x01;
    let soma: u32 = f[..19].iter().map(|&x| x as u32).sum();
    f[19] = (soma & 0xFF) as u8;
    f
}

fn main() {
    let mut log = String::new();
    let p = |s: String, log: &mut String| {
        println!("{s}");
        let _ = writeln!(log, "{s}");
    };
    p("MonitorPeri - teste de bateria".into(), &mut log);
    p(format!("Vou escutar os aparelhos por {SEGUNDOS} segundos. Use os mouses e o teclado normalmente.\n"), &mut log);

    let api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            println!("Erro: {e}");
            return;
        }
    };
    let mut canais = Vec::new();
    for d in api.device_list() {
        let (vid, pid, page) = (d.vendor_id(), d.product_id(), d.usage_page());
        let interessa = vid == 0x1D57 || (vid == 0x3554 && page == 0xFF02) || (vid == 0x040B && page == 0xF100);
        if !interessa {
            continue;
        }
        let nome = format!("{vid:04X}:{pid:04X} if{} pág 0x{page:04X}", d.interface_number());
        match d.open_device(&api) {
            Ok(dev) => {
                let _ = dev.set_blocking_mode(false);
                p(format!("  aberto: {nome}"), &mut log);
                canais.push(Canal { nome, vid, page, dev });
            }
            Err(_) => p(format!("  (o Windows não deixou abrir {nome}, normal para mouse/teclado)"), &mut log),
        }
    }
    p(String::new(), &mut log);

    let inicio = Instant::now();
    let mut ultima_pergunta = Instant::now() - Duration::from_secs(10);
    let mut perguntas = 0;
    let mut recebidas = 0;
    while inicio.elapsed() < Duration::from_secs(SEGUNDOS) {
        // Pergunta ao teclado: duas vezes com 500 ms de intervalo, a cada 10 s.
        if perguntas % 2 == 1 && ultima_pergunta.elapsed() >= Duration::from_millis(500)
            || ultima_pergunta.elapsed() >= Duration::from_secs(10)
        {
            for c in canais.iter().filter(|c| c.vid == 0x3554 && c.page == 0xFF02) {
                let f = pergunta_teclado();
                match c.dev.write(&f) {
                    Ok(_) => p(format!("[{:>5} ms] -> teclado: {}", inicio.elapsed().as_millis(), hex(&f)), &mut log),
                    Err(e) => p(format!("[{:>5} ms] erro ao perguntar ao teclado: {e}", inicio.elapsed().as_millis()), &mut log),
                }
            }
            perguntas += 1;
            ultima_pergunta = Instant::now();
        }
        for c in &canais {
            let mut buf = [0u8; 64];
            if let Ok(n) = c.dev.read(&mut buf) {
                if n == 0 || recebidas > 400 {
                    continue;
                }
                let b = &buf[..n];
                let t = inicio.elapsed().as_millis();
                let mut extra = String::new();
                if c.vid == 0x1D57 && n >= 5 && b[0] == 0x03 && b[2] == 0x40 {
                    let estado = match b[3] {
                        1 => "usando a bateria",
                        2 => "carregando",
                        3 => "carga completa",
                        _ => "estado desconhecido",
                    };
                    extra = format!("   <== BATERIA DO MOUSE: nível bruto {} ({estado})", b[4]);
                } else if c.vid == 0x3554 && n >= 6 && (b[0] == 0x0A || b[1] == 0x0A) {
                    extra = format!("   <== possível BATERIA DO TECLADO: byte6={} byte7={}", b[5], b.get(6).copied().unwrap_or(0));
                }
                // Movimento normal do mouse não interessa: só mostra o que não for relatório de mouse comum
                if c.vid == 0x1D57 && extra.is_empty() && b[0] != 0x03 {
                    continue;
                }
                recebidas += 1;
                p(format!("[{t:>5} ms] <- {}: {}{extra}", c.nome, hex(b)), &mut log);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if recebidas == 0 {
        p("Nenhuma mensagem recebida.".into(), &mut log);
    }
    let caminho = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("relatorio-bateria.txt")))
        .unwrap_or_else(|| "relatorio-bateria.txt".into());
    let _ = std::fs::write(&caminho, &log);
    println!("\nRelatório salvo em: {}\nPode fechar esta janela.", caminho.display());
    let mut s = String::new();
    let _ = io::stdin().read_line(&mut s);
}
