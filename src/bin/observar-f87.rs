#[path = "../leitor.rs"]
#[allow(dead_code)]
mod leitor;

fn main() {
    println!("Observador da configuração do teclado Aula F87");
    leitor::observar_config_f87();
}
