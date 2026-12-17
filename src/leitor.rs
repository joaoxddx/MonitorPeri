//! Conversa com os periféricos numa thread separada.
//!
//! Bateria:
//! - Mouses Attack Shark (receptor Xenta 1D57:FA60): o mouse manda sozinho, a cada ~2 s,
//!   `03 <modelo> 40 <estado> <nível>`. Só escutamos.
//! - Teclado Aula F87 (receptor 3554:FA09): a cada 60 s mandamos a pergunta de status
//!   (relatório 0x13, comando 0x05) e lemos a resposta `13 0A ...`.
//! - Bluetooth: perguntamos ao Windows a porcentagem que ele já conhece.
//!
//! LEDs (comandos que chegam da interface pelo canal `Comando`):
//! - Mouses: relatório de recurso 0x05 (15 bytes), documentado no projeto
//!   attack-shark-x11-linux (docs/PROTOCOL.md).
//! - Teclado: sequência ler config → gravar config → paleta → salvar, documentada no
//!   projeto Aula-F87-Controller (docs/PROTOCOL.md).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Estado {
    Bateria,
    Carregando,
    Cheio,
    /// Logo depois da carga: a tensão ainda está caindo e o número não é confiável.
    Medindo,
}

#[derive(Clone, Debug)]
pub struct Leitura {
    pub nome: String,
    pub pct: u8,
    pub estado: Estado,
    pub via: &'static str,
    pub quando: Instant,
}

pub type Mapa = Arc<Mutex<BTreeMap<String, Leitura>>>;
/// Resultado do último comando de LED, por aparelho (ex.: "x11" → "Aplicado").
pub type Avisos = Arc<Mutex<HashMap<String, String>>>;

#[derive(Clone, Debug)]
pub enum Comando {
    /// modo: 0=desligado 1=estático 2=respiração 3=neon 4=respiração colorida 5=DPI 6=respiração DPI
    LedMouse { id: String, modo: u8, cor: (u8, u8, u8), brilho: u8, velocidade: u8, sono_min: u8 },
    /// efeito: número do efeito da Aula (0 = desligado). brilho e velocidade de 0 a 4.
    /// lateral: [efeito 0-4, cor 0-6, velocidade 0-4, brilho 0-4] da luz da lateral (None = não mexe).
    LedTeclado { efeito: u8, cor: Option<(u8, u8, u8)>, brilho: u8, velocidade: u8, lateral: Option<[u8; 4]> },
}

/// Depois desse tempo sem notícias, o aparelho some da bandeja (desligado ou dormindo).
const VALIDADE: Duration = Duration::from_secs(180);

fn registro(texto: &str) {
    // Fica ao lado do .exe, para ser fácil de achar
    let Some(pasta) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return };
    let arq = pasta.join("registro.txt");
    if std::fs::metadata(&arq).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&arq);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(arq) {
        use std::io::Write;
        let seg = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        // Horário de Brasília (UTC-3)
        let local = (seg + 86400 - 3 * 3600) % 86400;
        let _ = writeln!(f, "[{:02}:{:02}:{:02}] {texto}", local / 3600, (local / 60) % 60, local % 60);
    }
}

fn hex(b: &[u8]) -> String {
    let mut s = String::new();
    for x in b {
        let _ = write!(s, "{x:02X} ");
    }
    s
}

/// Identifica o receptor físico pelo caminho do Windows: todas as "coleções" de um
/// mesmo dongle compartilham o trecho `7&xxxxxxxx` do caminho.
fn chave_dongle(caminho: &str) -> String {
    let p = caminho.to_uppercase();
    for parte in p.split('#') {
        let mut t = parte.split('&');
        if let (Some(a), Some(b)) = (t.next(), t.next()) {
            if a.len() == 1 && a.chars().all(|c| c.is_ascii_digit()) {
                return format!("{a}&{b}");
            }
        }
    }
    p
}

struct Mouse {
    chave: String,
    dev: HidDevice,
}

struct Abertos {
    mouses: Vec<Mouse>,
    teclado: Option<HidDevice>,
    /// O F87 com cabo aparece também como aparelho USB com fio (258A:010C).
    teclado_no_cabo: bool,
}

fn abrir(api: &mut HidApi) -> Abertos {
    let _ = api.refresh_devices();
    let mut a = Abertos { mouses: Vec::new(), teclado: None, teclado_no_cabo: false };
    for d in api.device_list() {
        let (vid, page) = (d.vendor_id(), d.usage_page());
        if vid == 0x258A && d.product_id() == 0x010C {
            a.teclado_no_cabo = true;
        }
        let quer = (vid == 0x1D57 && page == 0x000A) || (vid == 0x3554 && page == 0xFF02);
        if !quer {
            continue;
        }
        if let Ok(dev) = d.open_device(api) {
            let _ = dev.set_blocking_mode(false);
            if vid == 0x1D57 {
                a.mouses.push(Mouse { chave: chave_dongle(&d.path().to_string_lossy()), dev });
            } else if a.teclado.is_none() {
                a.teclado = Some(dev);
            }
        }
    }
    a
}

fn quadro_teclado(cmd: u8, sub: u8, seq: u8, dados: &[u8]) -> [u8; 20] {
    let mut f = [0u8; 20];
    f[0] = 0x13;
    f[1] = cmd;
    f[2] = sub;
    f[3] = seq;
    for (i, b) in dados.iter().take(15).enumerate() {
        f[4 + i] = *b;
    }
    soma_teclado(&mut f);
    f
}

fn soma_teclado(f: &mut [u8; 20]) {
    let s: u32 = f[..19].iter().map(|&x| x as u32).sum();
    f[19] = (s & 0xFF) as u8;
}

fn pergunta_teclado() -> [u8; 20] {
    quadro_teclado(0x05, 0x01, 0, &[])
}

/// Modelo do mouse pelo byte que vem nas mensagens dele.
fn id_do_modelo(m: u8) -> (String, String) {
    match m {
        0x55 => ("x11".into(), "Attack Shark X11".into()),
        0x10 => ("r1".into(), "Attack Shark R1".into()),
        m => (format!("mouse-{m:02x}"), format!("Mouse Attack Shark ({m:02X})")),
    }
}

fn modelo_do_id(id: &str) -> Option<u8> {
    match id {
        "x11" => Some(0x55),
        "r1" => Some(0x10),
        _ => id.strip_prefix("mouse-").and_then(|h| u8::from_str_radix(h, 16).ok()),
    }
}

/// Bateria do mouse depois da carga. Logo depois de tirar o cabo, a tensão está alta e o mouse
/// mostra um valor maior que o real (82% → 96% em 3 minutos, 17/12). Mostramos "Medindo" até o
/// valor ficar 3 minutos sem mudar (no máximo 15 minutos) e, depois, o número nunca sobe sem cabo.
#[derive(Default)]
struct PosCargaMouse {
    bruto_anterior: Option<(u8, Estado)>,
    fim_da_carga: Option<Instant>,
    ultima_mudanca: Option<Instant>,
    mostrado: Option<u8>,
}

impl PosCargaMouse {
    fn medindo(&self, fim: Instant, agora: Instant) -> bool {
        let desde_fim = agora.duration_since(fim);
        let parado = self.ultima_mudanca.map_or(desde_fim, |t| agora.duration_since(t));
        desde_fim < Duration::from_secs(15 * 60) && parado < Duration::from_secs(3 * 60)
    }

    fn ajustar(&mut self, pct: u8, estado: Estado, agora: Instant) -> (u8, Estado) {
        let mudou = self.bruto_anterior.map(|(p, _)| p) != Some(pct);
        self.bruto_anterior = Some((pct, estado));
        if matches!(estado, Estado::Carregando | Estado::Cheio) {
            self.fim_da_carga = Some(agora);
            self.ultima_mudanca = None;
            self.mostrado = None;
            return (pct, estado);
        }
        if mudou {
            self.ultima_mudanca = Some(agora);
        }
        if let Some(fim) = self.fim_da_carga {
            if self.medindo(fim, agora) {
                return (pct, Estado::Medindo);
            }
            self.fim_da_carga = None;
        }
        let v = self.mostrado.map_or(pct, |m| m.min(pct));
        self.mostrado = Some(v);
        (v, estado)
    }
}

/// Interpreta a mensagem de bateria dos mouses Attack Shark.
fn mouse(b: &[u8]) -> Option<(String, String, u8, Estado)> {
    if b.len() < 5 || b[0] != 0x03 || b[2] != 0x40 {
        return None;
    }
    let estado = match b[3] {
        1 => Estado::Bateria,
        // Segundo o PROTOCOL.md do attack-shark-x11-linux: 2 = carga completa, 3 = carregando.
        2 => Estado::Cheio,
        3 => Estado::Carregando,
        _ => return None, // 0 = mouse dormindo/desconectado
    };
    let (id, nome) = id_do_modelo(b[1]);
    // O X11 manda a porcentagem direta; os outros, de 0 a 10 (passos de 10%).
    let pct = if b[1] == 0x55 || b[4] > 10 { b[4] } else { b[4].saturating_mul(10) };
    Some((id, nome, pct.min(100), estado))
}

/// Relatório 0x05 dos mouses: luz, tempo para dormir e debounce.
fn relatorio_led_mouse(modo: u8, cor: (u8, u8, u8), brilho: u8, velocidade: u8, sono_min: u8) -> [u8; 15] {
    let mut r = [0u8; 15];
    r[0] = 0x05;
    r[1] = 0x0F;
    r[2] = 0x01;
    r[3] = modo.min(6) << 4;
    let sono = sono_min.clamp(1, 30);
    let sono_profundo: u8 = 10; // minutos (padrão do fabricante)
    let velocidade = velocidade.clamp(1, 8);
    let brilho = brilho.clamp(1, 8);
    let balde = (sono_profundo - 1) / 16;
    r[4] = (balde << 4) | velocidade;
    r[5] = (0x08u8.wrapping_add(sono_profundo.wrapping_mul(0x10)) & 0xF0) | brilho;
    if modo != 0 {
        r[6] = cor.0;
        r[7] = cor.1;
        r[8] = cor.2;
    }
    r[9] = sono * 2;
    let debounce_ms: u8 = 8;
    r[10] = (debounce_ms - 4) / 2 + 2;
    let s: u16 = r[3..=10].iter().map(|&x| x as u16).sum();
    r[11] = (s >> 8) as u8;
    r[12] = (s & 0xFF) as u8;
    r
}

// ── Teclado Aula F87: modelos de fábrica (capturados do app oficial) ──
const CFG_PADRAO: [[u8; 15]; 10] = [
    [0x0E, 0x00, 0x03, 0x03, 0x01, 0x00, 0x00, 0x04, 0x04, 0x07, 0x00, 0x00, 0x20, 0x03, 0x00],
    [0x0E, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02, 0x01, 0x00, 0xFF, 0x0A, 0x00, 0x00, 0x00],
    [0x0E, 0x01, 0x00, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x0E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x0E, 0xFF, 0xFF, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47],
    [0x0E, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47],
    [0x0E, 0x04, 0x47, 0x04, 0x47, 0x04, 0x47, 0x04, 0x37, 0x04, 0x37, 0x04, 0x37, 0x04, 0x37],
    [0x0E, 0x07, 0x47, 0x07, 0x47, 0x07, 0x44, 0x07, 0x44, 0x07, 0x44, 0x07, 0x44, 0x07, 0x44],
    [0x0E, 0x07, 0x44, 0x07, 0x44, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
    [0x02, 0x5A, 0xA5, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
];
const PAL_A: [u8; 15] = [0x0E, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
const PAL_B: [u8; 15] = [0x0E, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0x00];
const PAL_C: [u8; 15] = [0x0E, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00];

fn paleta(cor: Option<(u8, u8, u8)>) -> Vec<[u8; 15]> {
    let mut v = Vec::with_capacity(37);
    for i in 0..37 {
        let p = match i {
            0 => [0x0E, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            1 => {
                let mut p = [0x0E, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0, 0, 0, 0xFF, 0, 0];
                if let Some((r, g, b)) = cor {
                    p[8] = r;
                    p[9] = g;
                    p[10] = b;
                    p[12] = 0xFF;
                }
                p
            }
            2..=20 => [PAL_A, PAL_B, PAL_C][(i - 2) % 3],
            36 => [0x08, 0x00, 0x00, 0x5A, 0xA5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            _ => [0x0E, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        v.push(p);
    }
    v
}

fn local_efeito(n: u8) -> Option<(usize, usize)> {
    match n {
        1..=6 => Some((4, 7 + (n as usize - 1) * 2)),
        7..=13 => Some((5, 5 + (n as usize - 7) * 2)),
        14..=18 => Some((6, 5 + (n as usize - 14) * 2)),
        _ => None,
    }
}

/// Manda um quadro e espera o eco (até 250 ms).
fn trocar(dev: &HidDevice, q: &[u8; 20]) -> Option<[u8; 20]> {
    dev.write(q).ok()?;
    let fim = Instant::now() + Duration::from_millis(250);
    while Instant::now() < fim {
        let mut b = [0u8; 64];
        match dev.read_timeout(&mut b, 50) {
            Ok(n) if n >= 20 && b[0] == 0x13 && b[1] == q[1] => {
                let mut r = [0u8; 20];
                r.copy_from_slice(&b[..20]);
                return Some(r);
            }
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

/// Cores de fábrica do F87, na ordem do número que o teclado usa (teste de 17/12):
/// 0 vermelho (ou a cor RGB da paleta), 1 verde, 2 azul, 3 amarelo, 4 rosa, 5 ciano, 6 branco.
/// O número 7 é o "colorido".
pub const CORES_F87: [(u8, u8, u8); 7] = [
    (0xEF, 0x44, 0x44),
    (0x22, 0xC5, 0x5E),
    (0x3B, 0x82, 0xF6),
    (0xFA, 0xCC, 0x15),
    (0xEC, 0x48, 0x99),
    (0x22, 0xD3, 0xEE),
    (0xFF, 0xFF, 0xFF),
];

/// A cor de fábrica mais próxima da cor pedida.
pub fn indice_cor_f87(c: (u8, u8, u8)) -> u8 {
    let d = |a: (u8, u8, u8)| {
        let f = |x: u8, y: u8| (x as i32 - y as i32).pow(2);
        f(a.0, c.0) + f(a.1, c.1) + f(a.2, c.2)
    };
    (0..CORES_F87.len()).min_by_key(|&i| d(CORES_F87[i])).unwrap_or(0) as u8
}

fn led_teclado(dev: &HidDevice, efeito: u8, cor: Option<(u8, u8, u8)>, brilho: u8, velocidade: u8, lateral: Option<[u8; 4]>) -> Result<(), String> {
    match cor {
        // Colorido: número 7.
        None => led_teclado_indice(dev, efeito, None, brilho, velocidade, Some(0x07), lateral),
        Some(c) => {
            let i = indice_cor_f87(c);
            // No número 0 o teclado usa a cor RGB da paleta, então mandamos vermelho puro.
            led_teclado_indice(dev, efeito, Some((0xFF, 0, 0)), brilho, velocidade, Some(i), lateral)
        }
    }
}

/// `indice`: força o nibble baixo do byte de velocidade (teste das cores de fábrica).
fn led_teclado_indice(dev: &HidDevice, efeito: u8, cor: Option<(u8, u8, u8)>, brilho: u8, velocidade: u8, indice: Option<u8>, lateral: Option<[u8; 4]>) -> Result<(), String> {
    registro(&format!("F87: efeito={efeito} cor={cor:?} número da cor={indice:?} brilho={brilho} vel={velocidade} lateral={lateral:?}"));
    // Fase 1: ler a configuração atual (10 fragmentos)
    let _ = dev.write(&quadro_teclado(0x44, 0x01, 0, &[]));
    let mut cfg: [Option<[u8; 20]>; 10] = [None; 10];
    let fim = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < fim && cfg.iter().any(|c| c.is_none()) {
        let mut b = [0u8; 64];
        if let Ok(n) = dev.read_timeout(&mut b, 100) {
            if n >= 20 && b[0] == 0x13 && b[1] == 0x44 && b[2] == 0x0A && (b[3] as usize) < 10 {
                let mut r = [0u8; 20];
                r.copy_from_slice(&b[..20]);
                cfg[b[3] as usize] = Some(r);
            }
        }
    }
    let lidos = cfg.iter().filter(|c| c.is_some()).count();
    registro(&format!("F87: config lida {lidos}/10"));

    // Fase 2: gravar (ler-modificar-gravar; sem leitura, usa o padrão de fábrica)
    let colorido = cor.is_none() && efeito != 0;
    for seq in 0..10usize {
        let mut f = match cfg[seq] {
            Some(q) if lidos == 10 => q,
            _ => quadro_teclado(0x04, 0x0A, seq as u8, &CFG_PADRAO[seq]),
        };
        f[1] = 0x04;
        if seq == 0 {
            f[8] = 0x01;
            f[14] = 0x00;
            f[15] = efeito;
            f[17] = if efeito != 0 { 0x01 } else { 0x03 };
        }
        // Luz da lateral: config 1, bytes 9 a 12 (achado com o observar-f87 em 17/12:
        // 9 = efeito 0-4, 10 = cor 0-6, 11 = brilho, 12 = velocidade; o teste de 17/12 mostrou
        // que mudar o byte 11 não altera a velocidade).
        if seq == 1 {
            if let Some([e, c, v, b]) = lateral {
                f[9] = e.min(4);
                f[10] = c.min(6);
                f[11] = b.min(4);
                // Velocidade vai de 0 a 3 (4 deixou lento no teste de 17/12, 3 é o mais rápido).
                f[12] = v.min(3);
            }
        }
        if let Some((s, o)) = local_efeito(efeito) {
            if s == seq {
                f[o] = brilho.min(4);
                f[o + 1] = (velocidade.min(4) << 4) | indice.unwrap_or(if colorido { 0x07 } else { 0x00 });
            }
        }
        soma_teclado(&mut f);
        if trocar(dev, &f).is_none() {
            registro(&format!("F87: sem eco no fragmento de config {seq}: {}", hex(&f)));
        }
    }
    // Fase 3: paleta
    for (i, p) in paleta(cor).iter().enumerate() {
        let f = quadro_teclado(0x09, 0x25, i as u8, p);
        if trocar(dev, &f).is_none() {
            registro(&format!("F87: sem eco na paleta {i}"));
        }
    }
    // Fase 4: salvar
    let salvar = quadro_teclado(0x0A, 0x01, 0, &[0x04, 0x07]);
    // O eco de salvar chega devagar (o teclado grava na memória antes de responder).
    let _ = dev.write(&salvar);
    let fim = Instant::now() + Duration::from_millis(1500);
    let mut eco = None;
    while Instant::now() < fim && eco.is_none() {
        let mut b = [0u8; 64];
        match dev.read_timeout(&mut b, 100) {
            Ok(n) if n >= 6 && b[0] == 0x13 && b[1] == 0x0A && b[5] == 0x07 => eco = Some(()),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    match eco {
        Some(_) => Ok(()),
        None => {
            registro("F87: sem eco ao salvar");
            if lidos == 10 { Ok(()) } else { Err("O teclado não respondeu. Ele está ligado?".into()) }
        }
    }
}

fn led_mouse(api: &mut HidApi, chave: &str, relatorio: &[u8; 15]) -> Result<(), String> {
    let _ = api.refresh_devices();
    let mut tentativas = 0;
    for d in api.device_list() {
        if d.vendor_id() != 0x1D57 || chave_dongle(&d.path().to_string_lossy()) != chave {
            continue;
        }
        let Ok(dev) = d.open_device(api) else { continue };
        tentativas += 1;
        match dev.send_feature_report(relatorio) {
            Ok(()) => {
                registro(&format!(
                    "Mouse: enviado pela coleção pág 0x{:04X} if{}: {}",
                    d.usage_page(),
                    d.interface_number(),
                    hex(relatorio)
                ));
                return Ok(());
            }
            Err(e) => registro(&format!("Mouse: coleção pág 0x{:04X} recusou: {e}", d.usage_page())),
        }
    }
    Err(if tentativas == 0 { "O receptor do mouse não foi encontrado.".into() } else { "O mouse recusou o comando.".into() })
}

pub fn iniciar(mapa: Mapa, avisos: Avisos) -> Sender<Comando> {
    let (tx, rx): (Sender<Comando>, Receiver<Comando>) = channel();
    std::thread::spawn(move || {
        let Ok(mut api) = HidApi::new() else { return };
        let mut abertos = abrir(&mut api);
        let mut dongle_do_modelo: HashMap<u8, String> = HashMap::new();
        let mut ultima_varredura = Instant::now();
        let mut proxima_pergunta = Instant::now();
        let mut pergunta_extra: Option<Instant> = None;
        let mut proximo_bt = Instant::now();
        let mut ultima_resposta_teclado: Option<Vec<u8>> = None;
        let mut teclado_suave: Option<f32> = None;
        let mut fim_da_carga: Option<Instant> = None;
        let mut historico: Vec<(Instant, u8)> = Vec::new();
        // Mouses depois da carga: a leitura vem da tensão, que fica alta logo depois do cabo.
        let mut pos_carga: HashMap<String, PosCargaMouse> = HashMap::new();

        loop {
            let agora = Instant::now();

            if agora.duration_since(ultima_varredura) > Duration::from_secs(10) {
                let cabo_antes = abertos.teclado_no_cabo;
                abertos = abrir(&mut api);
                if cabo_antes != abertos.teclado_no_cabo {
                    registro(&format!("F87: cabo {}", if abertos.teclado_no_cabo { "conectado" } else { "desconectado" }));
                    proxima_pergunta = agora;
                }
                ultima_varredura = agora;
            }

            // Comandos de LED vindos da interface
            while let Ok(cmd) = rx.try_recv() {
                let (id, res) = match cmd {
                    Comando::LedMouse { id, modo, cor, brilho, velocidade, sono_min } => {
                        let r = relatorio_led_mouse(modo, cor, brilho, velocidade, sono_min);
                        let res = match modelo_do_id(&id).and_then(|m| dongle_do_modelo.get(&m)) {
                            Some(chave) => led_mouse(&mut api, &chave.clone(), &r),
                            None => Err("Mexa o mouse para ele acordar e tente de novo.".into()),
                        };
                        (id, res)
                    }
                    Comando::LedTeclado { efeito, cor, brilho, velocidade, lateral } => {
                        let res = match &abertos.teclado {
                            Some(dev) => led_teclado(dev, efeito, cor, brilho, velocidade, lateral),
                            None => Err("O receptor do teclado não foi encontrado.".into()),
                        };
                        ("f87".to_string(), res)
                    }
                };
                let texto = match res {
                    Ok(()) => "Aplicado".to_string(),
                    Err(e) => e,
                };
                registro(&format!("{id}: {texto}"));
                avisos.lock().unwrap().insert(id, texto);
            }

            // Mouses: só escuta
            let mut falhou = false;
            // O mouse só manda mensagem quando algo muda: encerra o "Medindo" pelo relógio também.
            for (id, pc) in pos_carga.iter_mut() {
                if pc.fim_da_carga.is_some_and(|t| !pc.medindo(t, agora)) {
                    pc.fim_da_carga = None;
                    if let Some(l) = mapa.lock().unwrap().get_mut(id) {
                        if l.estado == Estado::Medindo {
                            l.estado = Estado::Bateria;
                            pc.mostrado = Some(l.pct);
                        }
                    }
                }
            }
            for m in &abertos.mouses {
                let mut buf = [0u8; 64];
                loop {
                    match m.dev.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let b = &buf[..n];
                            if let Some((id, nome, pct, estado)) = mouse(b) {
                                dongle_do_modelo.insert(b[1], m.chave.clone());
                                let pc = pos_carga.entry(id.clone()).or_default();
                                if pc.bruto_anterior != Some((pct, estado)) {
                                    registro(&format!("Mouse {id}: {}", hex(b)));
                                }
                                let (pct, estado) = pc.ajustar(pct, estado, agora);
                                mapa.lock().unwrap().insert(id, Leitura { nome, pct, estado, via: "dongle", quando: agora });
                            } else if n >= 5 && b[0] == 0x03 && b[2] == 0x50 {
                                // Confirmação de comando: 03 <modelo> 50 <status> <relatório>
                                let (id, _) = id_do_modelo(b[1]);
                                let t = if b[3] == 0 { "Aplicado" } else { "O mouse recusou o comando." };
                                registro(&format!("Mouse {id}: confirmação {}", hex(b)));
                                avisos.lock().unwrap().insert(id, t.into());
                            }
                        }
                        Err(_) => {
                            falhou = true;
                            break;
                        }
                    }
                }
            }

            // Teclado: pergunta duas vezes (a primeira só "acorda" o receptor)
            if let Some(dev) = &abertos.teclado {
                let mandar = agora >= proxima_pergunta || pergunta_extra.is_some_and(|t| agora >= t);
                if mandar {
                    if dev.write(&pergunta_teclado()).is_err() {
                        falhou = true;
                    }
                    if agora >= proxima_pergunta {
                        proxima_pergunta = agora + Duration::from_secs(20);
                        pergunta_extra = Some(agora + Duration::from_millis(500));
                    } else {
                        pergunta_extra = None;
                    }
                }
                let mut buf = [0u8; 64];
                while let Ok(n) = dev.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let b = &buf[..n];
                    // Só a resposta de bateria (`13 0A 01 00 04 05`). O eco de "salvar LED"
                    // (`13 0A 01 00 04 07`) começa igual e tem zero no byte 6.
                    if n >= 8 && b[0] == 0x13 && b[1] == 0x0A && b[2] == 0x01 && b[4] == 0x04 && b[5] == 0x05 && b[6] <= 100 {
                        if ultima_resposta_teclado.as_deref() != Some(&b[..n.min(20)]) {
                            registro(&format!(
                                "F87 status (cabo={}): {}",
                                if abertos.teclado_no_cabo { "sim" } else { "não" },
                                hex(&b[..n.min(20)])
                            ));
                            ultima_resposta_teclado = Some(b[..n.min(20)].to_vec());
                        }
                        // Byte 7: o bit 0x10 liga quando o cabo está carregando o teclado
                        // (visto no teste de 17/12: 01 = bateria, 11/10 = carregando).
                        let carregando = b[7] & 0x10 != 0 || abertos.teclado_no_cabo;
                        let bruto = b[6];
                        // Uma amostra por rodada de perguntas (cada 20 s)
                        if historico.last().is_none_or(|(t, _)| agora.duration_since(*t) > Duration::from_secs(5)) {
                            historico.push((agora, bruto));
                            if historico.len() > 6 {
                                historico.remove(0);
                            }
                        }
                        // Depois da carga, a tensão fica alta e cai ~1% a cada 20 s por vários
                        // minutos. Enquanto ela estiver caindo rápido, o número não é confiável.
                        let caindo_rapido = historico.len() >= 4
                            && historico.windows(2).rev().take(3).all(|w| w[1].1 < w[0].1);
                        let recem_tirado = fim_da_carga.is_some_and(|t| agora.duration_since(t) < Duration::from_secs(60));
                        let estavel = historico.len() >= 4
                            && historico.iter().rev().take(4).all(|(_, v)| *v == bruto);
                        if estavel || fim_da_carga.is_some_and(|t| agora.duration_since(t) > Duration::from_secs(30 * 60)) {
                            fim_da_carga = None;
                        }
                        let medindo = !carregando && (recem_tirado || caindo_rapido || (fim_da_carga.is_some() && !estavel));
                        let pct = if carregando {
                            teclado_suave = None;
                            fim_da_carga = Some(agora);
                            historico.clear();
                            bruto
                        } else if medindo {
                            teclado_suave = None;
                            bruto
                        } else {
                            // Estável: suaviza e não deixa o número subir sem estar carregando.
                            let v = match teclado_suave {
                                None => bruto as f32,
                                Some(ant) => (ant * 0.85 + bruto as f32 * 0.15).min(ant),
                            };
                            teclado_suave = Some(v);
                            v.round() as u8
                        };
                        let estado = if medindo {
                            Estado::Medindo
                        } else if !carregando {
                            Estado::Bateria
                        } else if bruto >= 100 {
                            Estado::Cheio
                        } else {
                            Estado::Carregando
                        };
                        mapa.lock().unwrap().insert(
                            "f87".into(),
                            Leitura { nome: "Aula F87".into(), pct, estado, via: "dongle", quando: agora },
                        );
                    }
                }
            }

            if falhou {
                abertos = abrir(&mut api);
                ultima_varredura = agora;
            }

            if agora >= proximo_bt {
                proximo_bt = agora + Duration::from_secs(60);
                let lidos = bluetooth::ler();
                let mut m = mapa.lock().unwrap();
                m.retain(|k, _| !k.starts_with("bt:"));
                for (id, nome, pct) in lidos {
                    m.insert(format!("bt:{id}"), Leitura { nome, pct, estado: Estado::Bateria, via: "Bluetooth", quando: agora });
                }
            }

            mapa.lock().unwrap().retain(|k, l| k.starts_with("bt:") || agora.duration_since(l.quando) < VALIDADE);

            std::thread::sleep(Duration::from_millis(50));
        }
    });
    tx
}

#[cfg(windows)]
mod bluetooth {
    //! Lê a propriedade de bateria que o Windows guarda para aparelhos Bluetooth
    //! ({104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2), sem abrir o PowerShell.
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Devices::Properties::*;
    use windows_sys::Win32::Foundation::DEVPROPKEY;
    use windows_sys::core::GUID;

    const BATERIA: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 };

    fn prop(no: u32, chave: &DEVPROPKEY, buf: &mut [u8]) -> Option<(u32, usize)> {
        let mut tipo: u32 = 0;
        let mut tam: u32 = buf.len() as u32;
        let r = unsafe { CM_Get_DevNode_PropertyW(no, chave, &mut tipo, buf.as_mut_ptr(), &mut tam, 0) };
        (r == CR_SUCCESS).then_some((tipo, tam as usize))
    }

    fn texto(buf: &[u8], tam: usize) -> String {
        let u: Vec<u16> = buf[..tam].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
    }

    pub fn ler() -> Vec<(String, String, u8)> {
        let mut saida = Vec::new();
        unsafe {
            let mut tam: u32 = 0;
            if CM_Get_Device_ID_List_SizeW(&mut tam, std::ptr::null(), CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS {
                return saida;
            }
            let mut lista = vec![0u16; tam as usize];
            if CM_Get_Device_ID_ListW(std::ptr::null(), lista.as_mut_ptr(), tam, CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS {
                return saida;
            }
            let mut buf = vec![0u8; 1024];
            for id in lista.split(|&c| c == 0).filter(|s| !s.is_empty()) {
                let mut id0 = id.to_vec();
                id0.push(0);
                let mut no: u32 = 0;
                if CM_Locate_DevNodeW(&mut no, id0.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                    continue;
                }
                let Some((tipo, n)) = prop(no, &BATERIA, &mut buf) else { continue };
                if tipo != DEVPROP_TYPE_BYTE || n < 1 {
                    continue;
                }
                let pct = buf[0].min(100);
                let nome = match prop(no, &DEVPKEY_Device_FriendlyName, &mut buf) {
                    Some((_, n)) => texto(&buf, n),
                    None => String::from_utf16_lossy(id),
                };
                saida.push((String::from_utf16_lossy(id), nome, pct));
            }
        }
        saida.sort_by(|a, b| a.1.cmp(&b.1));
        saida.dedup_by(|a, b| a.1 == b.1);
        saida
    }
}

#[cfg(not(windows))]
mod bluetooth {
    pub fn ler() -> Vec<(String, String, u8)> {
        Vec::new()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mensagens_reais_dos_mouses() {
        let x11 = mouse(&[0x03, 0x55, 0x40, 0x01, 0x5A]).unwrap();
        assert_eq!((x11.1.as_str(), x11.2, x11.3), ("Attack Shark X11", 90, Estado::Bateria));
        let r1 = mouse(&[0x03, 0x10, 0x40, 0x01, 0x09]).unwrap();
        assert_eq!((r1.1.as_str(), r1.2), ("Attack Shark R1", 90));
        assert!(mouse(&[0x03, 0x10, 0x00, 0x00, 0xFF]).is_none());
    }

    #[test]
    fn checksum_da_pergunta() {
        assert_eq!(pergunta_teclado()[19], 0x19);
    }

    #[test]
    fn chave_do_dongle() {
        let a = r"\\?\HID#VID_1D57&PID_FA60&MI_02&Col03#7&2a1b3c4d&0&0002#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let b = r"\\?\HID#VID_1D57&PID_FA60&MI_02&Col01#7&2a1b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(chave_dongle(a), chave_dongle(b));
        assert_eq!(chave_dongle(a), "7&2A1B3C4D");
    }
}

/// Teste das cores do F87: "Fixo" com cada índice de cor 0..=8, 6 s cada.
#[allow(dead_code)]
pub fn teste_cores_f87() {
    let mut api = match HidApi::new() { Ok(a) => a, Err(e) => { println!("Erro: {e}"); return; } };
    let ab = abrir(&mut api);
    let Some(dev) = ab.teclado else { println!("Teclado F87 não encontrado. Ele está ligado pelo receptor?"); return; };
    for i in 0..=8u8 {
        println!("Agora: cor número {i}  (anote a cor do teclado)");
        registro(&format!("TESTE CORES: índice {i}"));
        if let Err(e) = led_teclado_indice(&dev, 1, Some((255, 0, 255)), 4, 2, Some(i), None) {
            println!("  falhou: {e}");
        }
        std::thread::sleep(Duration::from_secs(6));
    }
    println!("Fim. Pode fechar esta janela.");
}

/// Observa a configuração do F87 e mostra cada byte que muda (para achar a luz lateral).
#[allow(dead_code)]
pub fn observar_config_f87() {
    let mut api = match HidApi::new() { Ok(a) => a, Err(e) => { println!("Erro: {e}"); return; } };
    let ab = abrir(&mut api);
    let Some(dev) = ab.teclado else { println!("Teclado F87 não encontrado. Ele está ligado pelo receptor?"); return; };
    let mut ant: [Option<[u8; 20]>; 10] = [None; 10];
    println!("Pronto. Mude a luz da lateral pelo teclado (Fn + tecla) e espere 3 segundos a cada mudança.\n");
    loop {
        let _ = dev.write(&quadro_teclado(0x44, 0x01, 0, &[]));
        let mut cfg: [Option<[u8; 20]>; 10] = [None; 10];
        let fim = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < fim && cfg.iter().any(|c| c.is_none()) {
            let mut b = [0u8; 64];
            if let Ok(n) = dev.read_timeout(&mut b, 100) {
                if n >= 20 && b[0] == 0x13 && b[1] == 0x44 && b[2] == 0x0A && (b[3] as usize) < 10 {
                    let mut r = [0u8; 20];
                    r.copy_from_slice(&b[..20]);
                    cfg[b[3] as usize] = Some(r);
                }
            }
        }
        for i in 0..10 {
            let Some(c) = cfg[i] else { continue };
            match ant[i] {
                None => registro(&format!("CONFIG inicial cfg[{i}] {}", hex(&c))),
                Some(a) if a != c => {
                    let mut mud = String::new();
                    for k in 4..19 {
                        if a[k] != c[k] {
                            let _ = write!(mud, " byte{k}: {:02X}->{:02X}", a[k], c[k]);
                        }
                    }
                    println!("Mudou cfg[{i}]:{mud}");
                    registro(&format!("CONFIG mudou cfg[{i}]:{mud}  agora {}", hex(&c)));
                }
                _ => {}
            }
            ant[i] = Some(c);
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
}
