//! MonitorPeri - varredura de dispositivos
//!
//! Lista todos os dispositivos HID (mouses, teclados, headsets, dongles) conectados
//! ao PC e mostra os dados técnicos de cada um. Também pergunta ao Windows a bateria
//! dos aparelhos Bluetooth que informam isso.
//!
//! O programa só LÊ informações. Ele não envia nenhum comando aos aparelhos.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::process::Command;

use hidapi::{BusType, DeviceInfo, HidApi};

fn main() {
    let mut out = String::new();
    let _ = writeln!(out, "MonitorPeri - relatório de dispositivos");
    let _ = writeln!(out, "========================================\n");

    match HidApi::new() {
        Ok(api) => relatorio_hid(&api, &mut out),
        Err(e) => {
            let _ = writeln!(out, "Erro ao abrir a lista de dispositivos HID: {e}");
        }
    }

    relatorio_bluetooth(&mut out);

    print!("{out}");
    let escuta = escutar_canais();
    print!("{escuta}");
    out.push_str(&escuta);
    out.push_str(&identificar());

    // Salva o relatório ao lado do .exe
    let caminho = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("relatorio-dispositivos.txt")))
        .unwrap_or_else(|| "relatorio-dispositivos.txt".into());
    match std::fs::write(&caminho, &out) {
        Ok(_) => println!("\nRelatório salvo em: {}", caminho.display()),
        Err(e) => println!("\nNão consegui salvar o relatório ({e})."),
    }

    println!("\nPronto! Pode fechar esta janela.");
    linha();
}

fn barramento(b: BusType) -> &'static str {
    match b {
        BusType::Usb => "USB (cabo ou dongle)",
        BusType::Bluetooth => "Bluetooth",
        BusType::I2c => "I2C",
        BusType::Spi => "SPI",
        _ => "desconhecido",
    }
}

fn tipo_uso(page: u16, usage: u16) -> String {
    match (page, usage) {
        (0x01, 0x02) => "mouse".into(),
        (0x01, 0x06) => "teclado".into(),
        (0x01, 0x80) => "controle do sistema".into(),
        (0x0C, 0x01) => "teclas de mídia / volume".into(),
        (0x0B, _) => "telefonia (headset)".into(),
        (0x06, _) => "bateria (genérico)".into(),
        (0x84, _) | (0x85, _) => "energia / bateria".into(),
        (p, _) if p >= 0xF000 => "CANAL DO FABRICANTE (configuração/bateria)".into(),
        (p, u) => format!("outro (página 0x{p:04X}, uso 0x{u:04X})"),
    }
}

fn relatorio_hid(api: &HidApi, out: &mut String) {
    // Agrupa as interfaces por aparelho (VID:PID)
    let mut grupos: BTreeMap<(u16, u16), Vec<&DeviceInfo>> = BTreeMap::new();
    for d in api.device_list() {
        grupos.entry((d.vendor_id(), d.product_id())).or_default().push(d);
    }

    let _ = writeln!(out, "PARTE 1 - Dispositivos HID ({} aparelhos)\n", grupos.len());

    for ((vid, pid), lista) in &grupos {
        let primeiro = lista[0];
        let fabricante = primeiro.manufacturer_string().unwrap_or("?");
        let produto = primeiro.product_string().unwrap_or("?");
        let _ = writeln!(out, "----------------------------------------");
        let _ = writeln!(out, "{produto}  ({fabricante})");
        let _ = writeln!(out, "  VID:PID      {vid:04X}:{pid:04X}");
        let _ = writeln!(out, "  Conexão      {}", barramento(primeiro.bus_type()));
        if let Some(s) = primeiro.serial_number() {
            if !s.is_empty() {
                let _ = writeln!(out, "  Nº de série  {s}");
            }
        }
        let _ = writeln!(out, "  Interfaces:");
        for d in lista {
            let _ = writeln!(
                out,
                "    - interface {:>2} | página 0x{:04X} uso 0x{:04X} | {}",
                d.interface_number(),
                d.usage_page(),
                d.usage(),
                tipo_uso(d.usage_page(), d.usage())
            );

            // Para os canais do fabricante, lê o descritor (o "mapa" dos comandos aceitos).
            if d.usage_page() >= 0xF000 && !matches!(d.bus_type(), BusType::I2c) {
                match d.open_device(api) {
                    Ok(dev) => {
                        let mut buf = [0u8; 4096];
                        match dev.get_report_descriptor(&mut buf) {
                            Ok(n) => {
                                let _ = writeln!(out, "      descritor ({n} bytes): {}", hex(&buf[..n]));
                            }
                            Err(e) => {
                                let _ = writeln!(out, "      descritor: não disponível ({e})");
                            }
                        }
                    }
                    Err(e) => {
                        let _ = writeln!(out, "      não foi possível abrir: {e}");
                    }
                }
            }
        }
        let _ = writeln!(out);
    }
}

/// Fica 8 segundos "ouvindo" os canais do fabricante, sem enviar nada.
/// Alguns aparelhos mandam a bateria sozinhos de tempos em tempos.
fn escutar_canais() -> String {
    let mut out = String::new();
    println!("\nPARTE 3 - Escutando os canais do fabricante por 8 segundos.");
    println!("Mexa os mouses e aperte algumas teclas enquanto isso...");
    let _ = writeln!(out, "\nPARTE 3 - Mensagens recebidas nos canais do fabricante (8 s)\n");
    let Ok(api) = HidApi::new() else { return out };
    let mut abertos = Vec::new();
    for d in api.device_list() {
        let p = d.usage_page();
        if p >= 0xF000 && !matches!(d.bus_type(), BusType::I2c) {
            if let Ok(dev) = d.open_device(&api) {
                let _ = dev.set_blocking_mode(false);
                abertos.push((format!("{:04X}:{:04X} pág 0x{:04X}", d.vendor_id(), d.product_id(), p), dev));
            }
        }
    }
    let inicio = std::time::Instant::now();
    let mut total = 0;
    while inicio.elapsed().as_secs() < 8 {
        for (nome, dev) in &abertos {
            let mut buf = [0u8; 64];
            if let Ok(n) = dev.read(&mut buf) {
                if n > 0 && total < 200 {
                    total += 1;
                    let _ = writeln!(out, "  [{:>5} ms] {nome}: {}", inicio.elapsed().as_millis(), hex(&buf[..n]));
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if total == 0 {
        let _ = writeln!(out, "  Nenhuma mensagem espontânea ({} canais escutados).", abertos.len());
    }
    out
}

fn linha() -> String {
    let mut s = String::new();
    let _ = io::stdin().read_line(&mut s);
    s.trim().to_string()
}

fn retrato() -> BTreeMap<(u16, u16), BTreeMap<String, String>> {
    let mut m: BTreeMap<(u16, u16), BTreeMap<String, String>> = BTreeMap::new();
    if let Ok(api) = HidApi::new() {
        for d in api.device_list() {
            if matches!(d.bus_type(), BusType::Usb | BusType::Bluetooth) {
                m.entry((d.vendor_id(), d.product_id())).or_default().insert(
                    d.path().to_string_lossy().to_string(),
                    d.product_string().unwrap_or("?").to_string(),
                );
            }
        }
    }
    m
}

/// Pede para desconectar um dongle por vez e descobre qual sumiu.
fn identificar() -> String {
    let mut out = String::new();
    let _ = writeln!(out, "\nPARTE 4 - Qual receptor é de qual aparelho\n");
    println!("\nPARTE 4 - Vamos descobrir qual receptor é de qual aparelho.");
    loop {
        println!("\nDesconecte o dongle de UM aparelho e aperte Enter.");
        println!("(Se já fez com todos, digite fim e aperte Enter.)");
        let antes = retrato();
        if linha().eq_ignore_ascii_case("fim") { break; }
        std::thread::sleep(std::time::Duration::from_millis(800));
        let depois = retrato();
        let mut sumiu = Vec::new();
        for ((vid, pid), caminhos) in &antes {
            let resto = depois.get(&(*vid, *pid));
            let faltam = caminhos.keys().filter(|c| resto.map_or(true, |r| !r.contains_key(*c))).count();
            if faltam > 0 {
                let nome = caminhos.values().next().cloned().unwrap_or_default();
                sumiu.push(format!("{vid:04X}:{pid:04X} \"{nome}\" ({faltam} interfaces)"));
            }
        }
        if sumiu.is_empty() {
            println!("Não vi nenhum receptor sumir. Tente de novo.");
            continue;
        }
        println!("Sumiu: {}", sumiu.join(", "));
        println!("Qual aparelho era esse? (ex.: X11, R1, F87, H4)");
        let nome = linha();
        let _ = writeln!(out, "  {nome:<6} -> {}", sumiu.join(", "));
        println!("Pode reconectar o dongle. Aperte Enter quando ele voltar a funcionar.");
        linha();
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// Pergunta ao Windows (via PowerShell) a bateria de aparelhos Bluetooth.
/// A chave {104EA319-...} 2 é onde o Windows guarda a porcentagem informada pelo aparelho.
fn relatorio_bluetooth(out: &mut String) {
    let _ = writeln!(out, "PARTE 2 - Bateria informada pelo Windows (Bluetooth)\n");
    let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$k = '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2'
$achou = $false
Get-PnpDevice -PresentOnly | ForEach-Object {
  $b = Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName $k
  if ($b -and $b.Data -ne $null) {
    $achou = $true
    "  {0,-40} {1,3}%   ({2})" -f $_.FriendlyName, $b.Data, $_.Class
  }
}
if (-not $achou) { '  Nenhum aparelho Bluetooth informou bateria ao Windows.' }
Get-PnpDevice -PresentOnly -Class Bluetooth | Where-Object { $_.FriendlyName -notmatch 'Enumerator|Adapter|Radio|Microsoft|Intel|Realtek|MediaTek' } | ForEach-Object {
  "  [pareado] {0}  - {1}" -f $_.FriendlyName, $_.Status
}
"#;
    let res = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .output();
    match res {
        Ok(o) => {
            let txt = String::from_utf8_lossy(&o.stdout);
            let _ = writeln!(out, "{}", txt.trim_end());
        }
        Err(e) => {
            let _ = writeln!(out, "  Não consegui consultar o Windows: {e}");
        }
    }
}
