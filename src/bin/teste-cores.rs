#[path = "../leitor.rs"]
#[allow(dead_code)]
mod leitor;

fn main() {
    println!("Teste das cores do teclado Aula F87");
    println!("O teclado vai ficar em 'Fixo' e trocar de cor a cada 6 segundos.\n");
    leitor::teste_cores_f87();
    let _ = std::io::stdin().read_line(&mut String::new());
}
