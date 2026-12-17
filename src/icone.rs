//! Desenha o ícone da bandeja igual ao Figma: o desenho do aparelho (mouse, teclado
//! ou headset) em branco e, embaixo, uma barrinha de bateria na cor do nível.

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub const TAM: u32 = 32;
/// Valor especial: desenha um raio verde no lugar da barra (carregando).
pub const CARREGANDO: Option<u8> = Some(255);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Mouse,
    Teclado,
    Headset,
}

pub fn cor_do_nivel(pct: u8) -> [u8; 3] {
    if pct >= 50 {
        [0x34, 0xD3, 0x99]
    } else if pct >= 25 {
        [0xFB, 0xBF, 0x24]
    } else {
        [0xF8, 0x71, 0x71]
    }
}

const K: f32 = 0.552_284_8;

fn arredondado(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let k = r * K;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
}

fn linha(pb: &mut PathBuilder, x1: f32, y1: f32, x2: f32, y2: f32) {
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
}

/// Contorno do aparelho no espaço 24x24 (mesmos desenhos do Figma).
fn desenho(tipo: Tipo) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match tipo {
        Tipo::Mouse => {
            arredondado(&mut pb, 6.0, 3.0, 12.0, 18.0, 6.0);
            linha(&mut pb, 12.0, 7.0, 12.0, 11.0);
        }
        Tipo::Teclado => {
            arredondado(&mut pb, 2.0, 6.0, 20.0, 12.0, 2.0);
            for x in [6.0, 10.0, 14.0, 18.0] {
                linha(&mut pb, x, 10.0, x + 0.01, 10.0);
            }
            linha(&mut pb, 7.0, 14.0, 17.0, 14.0);
        }
        Tipo::Headset => {
            let k = 9.0 * K;
            pb.move_to(3.0, 14.0);
            pb.line_to(3.0, 12.0);
            pb.cubic_to(3.0, 12.0 - k, 12.0 - k, 3.0, 12.0, 3.0);
            pb.cubic_to(12.0 + k, 3.0, 21.0, 12.0 - k, 21.0, 12.0);
            pb.line_to(21.0, 14.0);
            arredondado(&mut pb, 3.0, 14.0, 4.0, 6.0, 1.0);
            arredondado(&mut pb, 17.0, 14.0, 4.0, 6.0, 1.0);
        }
    }
    pb.finish()
}

/// Gera os pixels RGBA (32x32) do ícone.
/// `pct = None` desenha o aparelho sem barra (ainda sem leitura).
pub fn desenhar(tipo: Tipo, pct: Option<u8>) -> Vec<u8> {
    let mut pm = Pixmap::new(TAM, TAM).expect("pixmap");
    let mut tinta = Paint::default();
    tinta.anti_alias = true;

    // Desenho do aparelho: ocupa a parte de cima (24x24 escalado para 25px)
    if let Some(path) = desenho(tipo) {
        tinta.set_color_rgba8(0xEC, 0xEE, 0xF3, 255);
        let traco = Stroke { width: 2.3, line_cap: LineCap::Round, ..Default::default() };
        let t = Transform::from_scale(25.0 / 24.0, 25.0 / 24.0).post_translate(3.5, -1.0);
        pm.stroke_path(&path, &tinta, &traco, t, None);
    }

    // Carregando: raio verde no canto inferior direito
    if pct == CARREGANDO {
        let mut pb = PathBuilder::new();
        let (ox, oy, e) = (13.5, 13.0, 0.75);
        let pts = [(13.0, 2.0), (3.0, 14.0), (12.0, 14.0), (11.0, 22.0), (21.0, 10.0), (12.0, 10.0)];
        pb.move_to(ox + pts[0].0 * e, oy + pts[0].1 * e);
        for (x, y) in &pts[1..] {
            pb.line_to(ox + x * e, oy + y * e);
        }
        pb.close();
        if let Some(raio) = pb.finish() {
            // contorno escuro para destacar sobre o desenho do aparelho
            tinta.set_color_rgba8(0x0E, 0x10, 0x15, 255);
            let borda = Stroke { width: 2.5, ..Default::default() };
            pm.stroke_path(&raio, &tinta, &borda, Transform::identity(), None);
            tinta.set_color_rgba8(0x34, 0xD3, 0x99, 255);
            pm.fill_path(&raio, &tinta, FillRule::Winding, Transform::identity(), None);
        }
    } else if let Some(p) = pct {
        let (x, y, w, h) = (4.0, 26.0, 24.0, 5.0);
        let mut pb = PathBuilder::new();
        arredondado(&mut pb, x, y, w, h, 2.5);
        if let Some(fundo) = pb.finish() {
            tinta.set_color_rgba8(0x3A, 0x40, 0x4D, 255);
            pm.fill_path(&fundo, &tinta, FillRule::Winding, Transform::identity(), None);
        }
        let cheio = (w * p.min(100) as f32 / 100.0).max(h);
        let mut pb = PathBuilder::new();
        arredondado(&mut pb, x, y, cheio, h, 2.5);
        if let Some(nivel) = pb.finish() {
            let c = cor_do_nivel(p);
            tinta.set_color_rgba8(c[0], c[1], c[2], 255);
            pm.fill_path(&nivel, &tinta, FillRule::Winding, Transform::identity(), None);
        }
    }

    // tiny-skia guarda cores pré-multiplicadas; a bandeja quer RGBA normal
    pm.pixels()
        .iter()
        .flat_map(|c| {
            let d = c.demultiply();
            [d.red(), d.green(), d.blue(), d.alpha()]
        })
        .collect()
}
