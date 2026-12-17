//! MonitorPeri - bandeja de bateria dos periféricos sem fio.
//!
//! - Um ícone por aparelho na bandeja: o desenho do aparelho com a barra de bateria.
//! - Clique esquerdo em qualquer ícone: abre o painel escuro (igual ao Figma).
//! - Clique direito: menu com "Abrir painel" e "Sair".

#![cfg_attr(windows, windows_subsystem = "windows")]

mod icone;
mod leitor;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use icone::Tipo;
use leitor::{Avisos, Comando, Estado, Leitura, Mapa};

slint::include_modules!();

fn tipo_de(id: &str, nome: &str) -> Tipo {
    let n = nome.to_lowercase();
    if id == "f87" || n.contains("keyboard") || n.contains("teclado") || n.contains("f87") {
        Tipo::Teclado
    } else if n.contains("fuxi") || n.contains("h4") || n.contains("headset") || n.contains("head") || n.contains("buds") {
        Tipo::Headset
    } else {
        Tipo::Mouse
    }
}

fn texto_estado(e: Estado) -> &'static str {
    match e {
        Estado::Bateria => "",
        Estado::Carregando => "Carregando",
        Estado::Cheio => "Carga completa",
        Estado::Medindo => "Medindo",
    }
}

fn icone(tipo: Tipo, pct: Option<u8>) -> Icon {
    Icon::from_rgba(icone::desenhar(tipo, pct), icone::TAM, icone::TAM).expect("ícone válido")
}

fn dica_de(id: &str, l: &Leitura) -> String {
    if so_raio(id, l) {
        format!("{} — carregando", l.nome)
    } else if l.estado == Estado::Medindo {
        format!("{} — medindo a bateria depois da carga", l.nome)
    } else {
        dica(l)
    }
}

fn dica(l: &Leitura) -> String {
    let e = texto_estado(l.estado);
    if e.is_empty() { format!("{} — {}%", l.nome, l.pct) } else { format!("{} — {}% · {}", l.nome, l.pct, e) }
}

struct Bandeja {
    icone: TrayIcon,
    ultimo: (u8, Estado),
}

thread_local! {
    /// Uma marca "Iniciar com o Windows" em cada ícone da bandeja; ficam sempre iguais.
    static ITENS_INICIO: RefCell<Vec<CheckMenuItem>> = const { RefCell::new(Vec::new()) };
}

/// Iniciar com o Windows: um valor em HKCU\...\Run com o caminho deste .exe.
/// Vem ligado; se a pessoa desligar, fica o arquivo "sem-inicio.txt" em %APPDATA%\MonitorPeri.
mod inicio {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};

    const CHAVE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const NOME: &str = "MonitorPeri";

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn marca() -> Option<std::path::PathBuf> {
        let base = std::env::var_os("APPDATA")?;
        Some(std::path::Path::new(&base).join("MonitorPeri").join("sem-inicio.txt"))
    }

    pub fn ligado() -> bool {
        !marca().is_some_and(|m| m.exists())
    }

    /// Grava (ou apaga) o valor no registro conforme a escolha guardada.
    pub fn aplicar() {
        let (chave, nome) = (w(CHAVE), w(NOME));
        unsafe {
            if ligado() {
                let Ok(exe) = std::env::current_exe() else { return };
                let dados = w(&format!("\"{}\"", exe.display()));
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    chave.as_ptr(),
                    nome.as_ptr(),
                    REG_SZ,
                    dados.as_ptr().cast(),
                    (dados.len() * 2) as u32,
                );
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, chave.as_ptr(), nome.as_ptr());
            }
        }
    }

    pub fn trocar() -> bool {
        let novo = !ligado();
        if let Some(m) = marca() {
            if novo {
                let _ = std::fs::remove_file(m);
            } else {
                if let Some(p) = m.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                let _ = std::fs::write(m, "O MonitorPeri não inicia com o Windows.\n");
            }
        }
        aplicar();
        novo
    }
}

fn novo_icone(tipo: Tipo, pct: Option<u8>, dica: &str) -> Option<TrayIcon> {
    let m = Menu::new();
    let abrir = MenuItem::with_id("abrir", "Abrir o MonitorPeri", true, None);
    let sair = MenuItem::with_id("sair", "Sair do MonitorPeri", true, None);
    let inicio = CheckMenuItem::with_id("inicio", "Iniciar com o Windows", true, inicio::ligado(), None);
    ITENS_INICIO.with(|v| v.borrow_mut().push(inicio.clone()));
    let _ = m.append_items(&[&abrir, &inicio, &PredefinedMenuItem::separator(), &sair]);
    TrayIconBuilder::new()
        .with_icon(icone(tipo, pct))
        .with_tooltip(dica)
        .with_menu(Box::new(m))
        .with_menu_on_left_click(false)
        .build()
        .ok()
}

/// Área livre da tela (sem a barra de tarefas), em pixels físicos.
#[cfg(windows)]
fn area_de_trabalho() -> (i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut r = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0);
    }
    (r.right, r.bottom)
}
#[cfg(not(windows))]
fn area_de_trabalho() -> (i32, i32) {
    (1920, 1040)
}

fn mostrar_painel(painel: &Painel) {
    let _ = painel.show();
    let w = painel.window();
    let escala = w.scale_factor();
    let tam = w.size();
    let (dir, baixo) = area_de_trabalho();
    let margem = (12.0 * escala) as i32;
    w.set_position(slint::PhysicalPosition::new(
        dir - tam.width as i32 - margem,
        baixo - tam.height as i32 - margem,
    ));
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|ww| ww.focus_window());
}

#[cfg(windows)]
fn ja_esta_rodando() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let nome: Vec<u16> = "MonitorPeri-instancia-unica\0".encode_utf16().collect();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, nome.as_ptr());
        GetLastError() == ERROR_ALREADY_EXISTS
    }
}
#[cfg(not(windows))]
fn ja_esta_rodando() -> bool {
    false
}

// ── Ajustes de luz guardados por aparelho ──

#[derive(Clone, Copy, Debug)]
struct Ajuste {
    efeito: i32,
    cor: (u8, u8, u8),
    colorido: bool,
    brilho: f32,
    velocidade: f32,
    sono: i32,
    /// Luz lateral do F87: [efeito, cor, velocidade, brilho]; None = o app nunca mexeu.
    lateral: Option<[u8; 4]>,
}

impl Ajuste {
    fn padrao(id: &str) -> Self {
        Ajuste {
            efeito: if id == "f87" { 1 } else { 2 },
            cor: (0x7C, 0x5C, 0xFF),
            colorido: false,
            brilho: 0.75,
            velocidade: 0.5,
            sono: 5,
            lateral: None,
        }
    }
}

fn arquivo_ajustes() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    let pasta = std::path::Path::new(&base).join("MonitorPeri");
    let _ = std::fs::create_dir_all(&pasta);
    Some(pasta.join("ajustes.txt"))
}

fn carregar_ajustes() -> BTreeMap<String, Ajuste> {
    let mut m = BTreeMap::new();
    let Some(arq) = arquivo_ajustes() else { return m };
    let Ok(txt) = std::fs::read_to_string(arq) else { return m };
    for linha in txt.lines() {
        let c: Vec<&str> = linha.split(';').collect();
        if c.len() != 9 && c.len() != 13 {
            continue;
        }
        let n = |i: usize| c[i].parse::<f32>().unwrap_or(0.0);
        m.insert(
            c[0].to_string(),
            Ajuste {
                efeito: n(1) as i32,
                cor: (n(2) as u8, n(3) as u8, n(4) as u8),
                colorido: c[5] == "1",
                brilho: n(6),
                velocidade: n(7),
                sono: (n(8) as i32).clamp(1, 30),
                lateral: (c.len() == 13).then(|| [n(9) as u8, n(10) as u8, n(11) as u8, n(12) as u8]),
            },
        );
    }
    m
}

fn salvar_ajustes(m: &BTreeMap<String, Ajuste>) {
    let Some(arq) = arquivo_ajustes() else { return };
    let mut s = String::new();
    for (id, a) in m {
        s.push_str(&format!(
            "{id};{};{};{};{};{};{:.2};{:.2};{}",
            a.efeito, a.cor.0, a.cor.1, a.cor.2, a.colorido as u8, a.brilho, a.velocidade, a.sono
        ));
        if let Some([e, c, v, b]) = a.lateral {
            s.push_str(&format!(";{e};{c};{v};{b}"));
        }
        s.push('\n');
    }
    let _ = std::fs::write(arq, s);
}

fn ef(nome: &str, codigo: i32, usa_cor: bool, usa_velocidade: bool) -> Efeito {
    Efeito { nome: nome.into(), codigo, usa_cor, usa_velocidade }
}

/// Efeitos que cada aparelho aceita (vazio = sem controle de luz).
fn efeitos_de(id: &str) -> Vec<Efeito> {
    if id == "f87" {
        vec![
            ef("Desligado", 0, false, false),
            ef("Fixo", 1, true, false),
            ef("Respiração", 2, true, true),
            ef("Arco-íris", 3, false, true),
            ef("Flash", 4, true, true),
            ef("Gotas", 5, true, true),
            ef("Ondulação", 7, true, true),
            ef("Estrelas", 8, true, true),
            ef("Cobrinha", 10, true, true),
            ef("Neon", 11, true, true),
            ef("Reação", 12, true, true),
            ef("Senoide", 13, true, true),
            ef("Moinho", 15, false, true),
            ef("Cascata", 16, false, true),
            ef("Florescer", 17, false, true),
        ]
    } else if id == "x11" || id == "r1" || id.starts_with("mouse-") {
        vec![
            ef("Desligado", 0, false, false),
            ef("Estático", 1, true, false),
            ef("Respiração", 2, true, true),
            ef("Neon", 3, false, true),
            ef("Resp. colorida", 4, false, true),
            ef("Cor do DPI", 5, false, false),
        ]
    } else {
        Vec::new()
    }
}

fn nota_de(id: &str) -> &'static str {
    match id {
        "r1" => "O controle de luz do R1 ainda está em teste: ele usa o mesmo protocolo do Attack Shark X6.",
        "f87" => "Cada mudança é gravada na memória do teclado. Ele pode piscar por um instante ao aplicar.",
        "x11" => "Também define o tempo para o mouse dormir (ao lado).",
        _ if id.starts_with("bt:") => "Pelo Bluetooth, o MonitorPeri só mostra a bateria. Para mudar a luz, use o dongle.",
        _ => "",
    }
}

fn comando(id: &str, a: &Ajuste, usa_cor: bool) -> Option<Comando> {
    if id == "f87" {
        Some(Comando::LedTeclado {
            efeito: a.efeito as u8,
            cor: if a.colorido || !usa_cor { None } else { Some(a.cor) },
            brilho: (a.brilho * 4.0).round() as u8,
            velocidade: (a.velocidade * 4.0).round() as u8,
            lateral: a.lateral,
        })
    } else if id == "x11" || id == "r1" || id.starts_with("mouse-") {
        Some(Comando::LedMouse {
            id: id.to_string(),
            modo: a.efeito as u8,
            cor: a.cor,
            brilho: 1 + (a.brilho * 7.0).round() as u8,
            velocidade: 1 + (a.velocidade * 7.0).round() as u8,
            sono_min: a.sono as u8,
        })
    } else {
        None
    }
}

fn aparelho_de(id: &str, l: &Leitura) -> Aparelho {
    Aparelho {
        id: id.into(),
        nome: l.nome.clone().into(),
        conexao: if l.via == "Bluetooth" { "Bluetooth".into() } else { "Dongle 2.4 GHz".into() },
        bluetooth: l.via == "Bluetooth",
        tipo: match tipo_de(id, &l.nome) {
            Tipo::Mouse => "mouse".into(),
            Tipo::Teclado => "teclado".into(),
            Tipo::Headset => "headset".into(),
        },
        pct: l.pct as i32,
        estado: texto_estado(l.estado).into(),
        so_raio: so_raio(id, l),
        medindo: l.estado == Estado::Medindo,
    }
}

/// Teclado carregando: mostra só o raio (o próprio teclado avisa quando chega a 100%).
fn so_raio(id: &str, l: &Leitura) -> bool {
    id == "f87" && matches!(l.estado, Estado::Carregando | Estado::Cheio)
}

/// Mostra na janela principal os ajustes do aparelho escolhido.
fn carregar_na_tela(p: &Principal, id: &str, ajustes: &BTreeMap<String, Ajuste>) {
    let efs = efeitos_de(id);
    let mut a = ajustes.get(id).copied().unwrap_or_else(|| Ajuste::padrao(id));
    if id == "f87" {
        // O F87 só tem as cores de fábrica: mostra só elas.
        a.cor = leitor::CORES_F87[leitor::indice_cor_f87(a.cor) as usize];
        let cores: Vec<slint::Color> =
            leitor::CORES_F87.iter().map(|&(r, g, b)| slint::Color::from_rgb_u8(r, g, b)).collect();
        p.set_paleta(ModelRc::new(VecModel::from(cores)));
    } else {
        let cores: Vec<slint::Color> = [0x7C5CFFu32, 0x34D399, 0xFBBF24, 0xF87171, 0x3B82F6, 0x22D3EE, 0xEC4899, 0xFFFFFF]
            .iter()
            .map(|&c| slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8))
            .collect();
        p.set_paleta(ModelRc::new(VecModel::from(cores)));
    }
    p.set_efeitos(ModelRc::new(VecModel::from(efs.clone())));
    p.set_efeito(a.efeito);
    p.set_efeito_atual(efs.iter().find(|e| e.codigo == a.efeito).cloned().unwrap_or_default());
    p.set_cor(slint::Color::from_rgb_u8(a.cor.0, a.cor.1, a.cor.2));
    p.set_colorido(a.colorido);
    p.set_aceita_colorido(id == "f87");
    p.set_mostrar_lateral(id == "f87");
    // Valores de quando o teclado foi observado (17/12), até o app mexer na lateral.
    let [le, lc, lv, lb] = a.lateral.unwrap_or([3, 0, 2, 3]);
    p.set_lat_efeito(le as i32);
    p.set_lat_cor(lc as i32);
    p.set_lat_velocidade(lv.min(3) as f32 / 3.0);
    p.set_lat_brilho(lb as f32 / 4.0);
    p.set_lat_mexida(a.lateral.is_some());
    p.set_brilho(a.brilho);
    p.set_velocidade(a.velocidade);
    p.set_sono_valor((a.sono - 1) as f32 / 29.0);
    p.set_mostrar_sono(id == "x11" || id == "r1" || id.starts_with("mouse-"));
    p.set_nota(nota_de(id).into());
    p.set_aviso("".into());
}

fn main() {
    if ja_esta_rodando() {
        return;
    }
    // Mantém o registro apontando para este .exe (as versões novas têm outro nome).
    inicio::aplicar();

    // Janela sem moldura, sem botão na barra de tarefas e com cantos arredondados do Windows 11
    let _ = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|a| {
            #[cfg(windows)]
            {
                use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
                a.with_skip_taskbar(true).with_corner_preference(CornerPreference::Round)
            }
            #[cfg(not(windows))]
            {
                a
            }
        })
        .select();

    let mapa: Mapa = Arc::new(Mutex::new(BTreeMap::new()));
    let avisos: Avisos = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let enviar = leitor::iniciar(mapa.clone(), avisos.clone());

    // ── Janela principal (visão geral + configurações) ──
    let principal = Principal::new().expect("criar a janela principal");
    let modelo_p = Rc::new(VecModel::<Aparelho>::default());
    principal.set_aparelhos(ModelRc::from(modelo_p.clone()));
    let ajustes: Rc<RefCell<BTreeMap<String, Ajuste>>> = Rc::new(RefCell::new(carregar_ajustes()));
    {
        let pw = principal.as_weak();
        let ajustes = ajustes.clone();
        let mapa = mapa.clone();
        principal.on_selecionar(move |id| {
            let Some(p) = pw.upgrade() else { return };
            p.set_selecionado(id.clone());
            if let Some(l) = mapa.lock().unwrap().get(id.as_str()) {
                p.set_atual(aparelho_de(&id, l));
            }
            carregar_na_tela(&p, &id, &ajustes.borrow());
        });
    }
    // Mudança na tela: espera meio segundo (o usuário pode estar arrastando) e envia
    let espera = Rc::new(slint::Timer::default());
    {
        let pw = principal.as_weak();
        let ajustes = ajustes.clone();
        let espera = espera.clone();
        let enviar = enviar.clone();
        let avisos = avisos.clone();
        principal.on_mudou(move || {
            let Some(p) = pw.upgrade() else { return };
            let id = p.get_selecionado().to_string();
            let efs = efeitos_de(&id);
            let atual = efs.iter().find(|e| e.codigo == p.get_efeito()).cloned().unwrap_or_default();
            p.set_efeito_atual(atual.clone());
            let c = p.get_cor();
            let a = Ajuste {
                efeito: p.get_efeito(),
                cor: (c.red(), c.green(), c.blue()),
                colorido: p.get_colorido(),
                brilho: p.get_brilho(),
                velocidade: p.get_velocidade(),
                sono: p.get_sono(),
                lateral: if id == "f87" && p.get_lat_mexida() {
                    Some([
                        p.get_lat_efeito() as u8,
                        p.get_lat_cor() as u8,
                        (p.get_lat_velocidade() * 3.0).round() as u8,
                        (p.get_lat_brilho() * 4.0).round() as u8,
                    ])
                } else {
                    ajustes.borrow().get(&id).and_then(|a| a.lateral)
                },
            };
            ajustes.borrow_mut().insert(id.clone(), a);
            salvar_ajustes(&ajustes.borrow());
            let Some(cmd) = comando(&id, &a, atual.usa_cor) else { return };
            p.set_aviso("Enviando...".into());
            avisos.lock().unwrap().remove(&id);
            let enviar = enviar.clone();
            espera.start(slint::TimerMode::SingleShot, Duration::from_millis(500), move || {
                let _ = enviar.send(cmd.clone());
            });
        });
    }

    let painel = Painel::new().expect("criar o painel");
    let modelo = Rc::new(VecModel::<Aparelho>::default());
    painel.set_aparelhos(ModelRc::from(modelo.clone()));
    let abrir_principal = {
        let pw = principal.as_weak();
        let painel_w = painel.as_weak();
        move |id: &str| {
            if let Some(pn) = painel_w.upgrade() {
                let _ = pn.hide();
            }
            if let Some(p) = pw.upgrade() {
                p.invoke_selecionar(id.into());
                let _ = p.show();
                use slint::winit_030::WinitWindowAccessor;
                p.window().with_winit_window(|w| {
                    w.set_minimized(false);
                    w.focus_window();
                });
            }
        }
    };
    {
        let abrir = abrir_principal.clone();
        painel.on_abrir_painel(move || abrir(""));
    }
    {
        let abrir = abrir_principal.clone();
        painel.on_configuracoes(move || abrir(""));
    }
    {
        let abrir = abrir_principal.clone();
        painel.on_abrir_aparelho(move |id| abrir(&id));
    }

    // Fecha o painel quando ele perde o foco (como os painéis do Windows)
    let fechado_em: Rc<RefCell<Instant>> = Rc::new(RefCell::new(Instant::now() - Duration::from_secs(5)));
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
        let fechado_em = fechado_em.clone();
        painel.window().on_winit_window_event(move |w, ev| {
            if let WindowEvent::Focused(false) = ev {
                let _ = w.hide();
                *fechado_em.borrow_mut() = Instant::now();
            }
            EventResult::Propagate
        });
    }

    let bandejas: Rc<RefCell<BTreeMap<String, Bandeja>>> = Rc::new(RefCell::new(BTreeMap::new()));

    // Atualiza ícones e painel a cada segundo
    let atualizar = {
        let bandejas = bandejas.clone();
        let modelo = modelo.clone();
        let modelo_p = modelo_p.clone();
        let mapa = mapa.clone();
        let avisos = avisos.clone();
        let pw = principal.as_weak();
        move || {
            let atual: BTreeMap<String, Leitura> = mapa.lock().unwrap().clone();
            let mut b = bandejas.borrow_mut();
            b.retain(|id, _| atual.contains_key(id) || (id == "_procurando" && atual.is_empty()));

            for (id, l) in &atual {
                let tipo = tipo_de(id, &l.nome);
                let nivel = if so_raio(id, l) {
                    icone::CARREGANDO
                } else if l.estado == Estado::Medindo {
                    None
                } else {
                    Some(l.pct)
                };
                match b.get_mut(id) {
                    Some(x) if x.ultimo == (l.pct, l.estado) => {}
                    Some(x) => {
                        let _ = x.icone.set_icon(Some(icone(tipo, nivel)));
                        let _ = x.icone.set_tooltip(Some(dica_de(id, l)));
                        x.ultimo = (l.pct, l.estado);
                    }
                    None => {
                        if let Some(t) = novo_icone(tipo, nivel, &dica_de(id, l)) {
                            b.insert(id.clone(), Bandeja { icone: t, ultimo: (l.pct, l.estado) });
                        }
                    }
                }
            }
            if atual.is_empty() && !b.contains_key("_procurando") {
                if let Some(t) = novo_icone(Tipo::Mouse, None, "MonitorPeri — procurando periféricos...") {
                    b.insert("_procurando".into(), Bandeja { icone: t, ultimo: (0, Estado::Bateria) });
                }
            }

            // Painel: mesma ordem dos ícones
            let novos: Vec<Aparelho> = atual.iter().map(|(id, l)| aparelho_de(id, l)).collect();
            for m in [&modelo, &modelo_p] {
                let iguais = m.row_count() == novos.len()
                    && novos.iter().enumerate().all(|(i, a)| m.row_data(i).as_ref() == Some(a));
                if !iguais {
                    m.set_vec(novos.clone());
                }
            }

            if let Some(p) = pw.upgrade() {
                let sel = p.get_selecionado().to_string();
                if let Some(a) = novos.iter().find(|a| a.id == sel) {
                    if p.get_atual() != *a {
                        p.set_atual(a.clone());
                    }
                }
                if let Some(t) = avisos.lock().unwrap().get(&sel) {
                    if p.get_aviso().as_str() != t {
                        p.set_aviso(t.into());
                    }
                }
                let alerta = novos
                    .iter()
                    .find(|a| a.pct < 25 && a.estado.is_empty())
                    .map(|a| format!("{} está com {}% de bateria. Conecte o cabo para carregar.", a.nome, a.pct))
                    .unwrap_or_default();
                if p.get_alerta().as_str() != alerta {
                    p.set_alerta(alerta.into());
                }
            }
        }
    };

    let relogio = slint::Timer::default();
    {
        let atualizar = atualizar.clone();
        atualizar();
        relogio.start(slint::TimerMode::Repeated, Duration::from_secs(1), atualizar);
    }

    // Cliques nos ícones e no menu
    let cliques = slint::Timer::default();
    {
        let painel = painel.as_weak();
        let fechado_em = fechado_em.clone();
        let abrir_principal = abrir_principal.clone();
        cliques.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
            let Some(painel) = painel.upgrade() else { return };
            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                    // Se o clique fechou o painel agora há pouco, não reabre
                    if painel.window().is_visible() {
                        let _ = painel.hide();
                    } else if fechado_em.borrow().elapsed() > Duration::from_millis(300) {
                        mostrar_painel(&painel);
                    }
                }
            }
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                match ev.id.0.as_str() {
                    "abrir" => abrir_principal(""),
                    "inicio" => {
                        let ligado = inicio::trocar();
                        ITENS_INICIO.with(|v| v.borrow().iter().for_each(|i| i.set_checked(ligado)));
                    }
                    "sair" => {
                        let _ = slint::quit_event_loop();
                    }
                    _ => {}
                }
            }
        });
    }

    let _ = slint::run_event_loop_until_quit();
}
