# MonitorPeri

Monitor de bateria e central de luzes para periféricos sem fio no Windows, feito em Rust.

O MonitorPeri fica na bandeja do Windows, com **um ícone para cada periférico**. Cada ícone mostra a bateria daquele aparelho. Ele também tem uma janela onde você troca **os LEDs do teclado e dos mouses**. A ideia é substituir os programas de cada fabricante por um app só, leve e com cara de site bem feito.

![Painel da bandeja](docs/imagens/print-real-bandeja.png)

## Para que serve

- Ver a bateria de todos os periféricos sem abrir nada: cada um tem o próprio ícone na bandeja, com uma barra colorida (verde, amarelo ou vermelho).
- Saber quando um aparelho está **carregando** (aparece um raio) e quando a carga terminou.
- Trocar o efeito, a cor, o brilho e a velocidade dos LEDs do teclado e dos mouses, e a luz lateral do teclado.
- Trocar o tempo para o mouse dormir.
- Fazer tudo isso gastando o mínimo de memória e processador (uns **3,5 MB de RAM** com a janela fechada).

## Aparelhos suportados

| Aparelho | Bateria | Carregando | LEDs | Observações |
|---|---|---|---|---|
| **Attack Shark X11** (mouse) | Sim, em % | Sim | Sim (6 efeitos, cor livre, brilho, velocidade, tempo para dormir) | Pelo receptor 2.4 GHz |
| **Attack Shark R1** (mouse) | Sim, de 10 em 10% | Sim | Experimental | Usa o mesmo protocolo do X11 |
| **Aula F87** (teclado) | Sim, em % | Sim (só o raio) | Sim (15 efeitos, 7 cores de fábrica + colorido, brilho, velocidade e luz lateral) | Pelo receptor 2.4 GHz |
| **Havit H4** (headset) | Só por Bluetooth | — | — | O receptor dele (aparece como "Fuxi-H3") ainda não teve o protocolo descoberto |
| Qualquer aparelho **Bluetooth** que informe bateria ao Windows | Sim | — | — | Lido pela mesma informação que o Windows mostra em Configurações |

Os aparelhos às vezes usam o receptor e às vezes o Bluetooth, nunca os dois ao mesmo tempo. O app mostra o que estiver ativo.

## Telas

### Ícones da bandeja

Um ícone por aparelho: o desenho do periférico e a barra de bateria. Quando está carregando, aparece um raio.

![Ícones da bandeja](docs/imagens/icones-bandeja.png)

### Painel da bandeja

Abre com um clique no ícone. Mostra todos os periféricos e fecha sozinho quando você clica fora.

![Painel da bandeja](docs/imagens/painel-bandeja.png)

### Visão geral

A janela completa, com um cartão para cada aparelho e um aviso quando algum está com bateria baixa.

![Visão geral](docs/imagens/visao-geral.png)

### Luzes do mouse

![LEDs do mouse](docs/imagens/leds-mouse.png)

### Luzes do teclado e luz lateral

![LEDs do teclado](docs/imagens/leds-teclado.png)

> As imagens das telas, menos a primeira, foram geradas a partir da própria interface com dados de exemplo. A primeira é um print do app rodando.

## Como usar

1. Baixe ou compile o `MonitorPeri.exe` (veja abaixo).
2. Abra o arquivo. Os ícones aparecem na bandeja (perto do relógio; pode ser preciso clicar na setinha `^`).
3. **Clique** num ícone para ver o painel. **Clique com o botão direito** para abrir a janela completa, ligar ou desligar o **Iniciar com o Windows** ou sair.
4. Na janela completa, escolha um aparelho à esquerda para trocar as luzes. Cada mudança é enviada na hora e fica gravada no próprio aparelho, mesmo com o app fechado.

O app já vem marcado para iniciar com o Windows. Ele grava o caminho do `.exe` em `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Por isso, depois de trocar de versão, abra a nova uma vez, e não mova o arquivo de lugar.

### Onde ficam os arquivos

| Arquivo | Para que serve |
|---|---|
| `%APPDATA%\MonitorPeri\ajustes.txt` | As luzes escolhidas para cada aparelho |
| `%APPDATA%\MonitorPeri\sem-inicio.txt` | Só existe se você desligou o "Iniciar com o Windows" |
| `registro.txt` (ao lado do `.exe`) | Registro do que o app mandou e recebeu, com horário. Ajuda a achar problemas. Limitado a 512 KB |

## Como funciona

### Visão geral

```
 Receptores USB (HID)       Bluetooth (Windows)
        │                         │
        ▼                         ▼
 ┌───────────────── leitor (thread própria) ─────────────────┐
 │ abre os receptores, lê a bateria, manda os comandos de LED │
 └──────────────┬────────────────────────────▲────────────────┘
                │ leituras (mapa compartilhado)│ comandos (canal)
                ▼                              │
 ┌──────────────────────── interface (Slint) ────────────────┐
 │ ícones da bandeja · painel · janela principal · ajustes   │
 └────────────────────────────────────────────────────────────┘
```

- **`src/leitor.rs`**: uma thread que conversa com os aparelhos pelo `hidapi`. A cada 10 segundos ela procura receptores novos, lê as mensagens de bateria dos mouses, pergunta a bateria do teclado a cada 20 segundos e lê o Bluetooth. Também executa os comandos de LED que a interface manda.
- **`src/main.rs`**: a interface. Cria os ícones da bandeja (`tray-icon`), o painel e a janela principal (`Slint`), guarda os ajustes e envia os comandos. Um único laço de eventos cuida de tudo, com dois temporizadores: um de 50 ms para cliques na bandeja e outro de 1 segundo para atualizar as telas.
- **`src/icone.rs`**: desenha os ícones da bandeja (32×32) com `tiny-skia`: o periférico, a barra de bateria e o raio.
- **`ui/*.slint`**: as telas. `painel.slint` é o painel da bandeja; `principal.slint` é a janela completa; `comum.slint` tem cores, ícones e peças em comum.

### Por que é leve

- Usa o renderizador **por software** do Slint. Não carrega GPU, navegador nem runtime.
- O `.exe` é compilado com `opt-level = "s"`, LTO, `panic = "abort"` e sem símbolos.
- Só uma cópia do app roda por vez (um mutex do Windows impede a segunda).
- A janela completa só é criada na primeira vez que você a abre. Ela gasta uns 3 MB a mais, que é o tamanho da imagem da janela na memória.

### Protocolos dos aparelhos

**Mouses Attack Shark (receptor `1D57:FA60`, interface 2)**

- O mouse manda sozinho a mensagem `03 <modelo> 40 <estado> <nível>` sempre que algo muda.
  - Modelo `0x55` = X11 (nível já em %), `0x10` = R1 (nível de 0 a 10).
  - Estado `1` = na bateria, `2` = carga completa, `3` = carregando, `0` = dormindo.
- Luzes: relatório de recurso `0x05` de 15 bytes com modo, brilho, velocidade, cor RGB, tempo para dormir e soma de verificação. O mouse confirma com `03 <modelo> 50 <status> ...`.

**Teclado Aula F87 (receptor `3554:FA09`, coleção `0xFF02`, relatório `0x13` de 20 bytes)**

- Bateria: o app pergunta `13 05 01 ...` e o teclado responde `13 0A 01 00 04 05 <%> <estado>`. O bit `0x10` do estado indica que está carregando.
- Luzes, em 4 fases: ler a configuração (10 partes), gravar a configuração alterada, enviar a paleta (37 partes) e salvar (`13 0A 01 00 04 07`).
- Descobertas feitas neste projeto, com o F87 de verdade:
  - A cor dos efeitos não usa o RGB da paleta. Ela usa um **número de cor de fábrica**, guardado na parte baixa do byte de velocidade: 0 vermelho, 1 verde, 2 azul, 3 amarelo, 4 rosa, 5 ciano, 6 branco, 7 colorido.
  - A **luz lateral** fica na parte 1 da configuração: byte 9 = efeito (0–4), byte 10 = cor (0–6), byte 11 = brilho, byte 12 = velocidade (0–3).
  - O eco de "salvar" começa igual à resposta de bateria (`13 0A 01 00 04 ...`). Por isso o app só aceita como bateria a resposta que termina em `05`.

**Bluetooth**: o app lê a propriedade de bateria que o Windows guarda para cada aparelho (`{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2`), a mesma que aparece em Configurações.

### A bateria logo depois da carga

O teclado e os mouses calculam a porcentagem **pela tensão da bateria**. No cabo, a tensão sobe na hora. Logo depois de tirar o cabo, ela ainda está alta e o número aparece maior que o real (exemplo: o mouse foi de 82% para 96% em 3 minutos). Depois ele cai aos poucos até o valor verdadeiro.

Para não mostrar um número enganoso, o app:

- enquanto o **teclado** carrega, mostra só o raio (o próprio teclado avisa quando chega a 100%);
- logo depois de tirar o cabo, mostra **"Medindo..."** até o valor parar de cair (teclado: 4 leituras iguais seguidas; mouse: 3 minutos sem mudar; no máximo 30 e 15 minutos);
- depois disso, não deixa o número subir sem o cabo. No teclado, também suaviza pequenas variações.

## Como compilar

O projeto foi feito para compilar no Linux gerando um `.exe` para Windows, mas também compila direto no Windows.

**No Windows** (com o [Rust](https://rustup.rs) instalado):

```powershell
cargo build --release
# o app fica em target\release\monitorperi.exe
```

**No Linux, gerando o `.exe` do Windows:**

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
# o app fica em target/x86_64-pc-windows-gnu/release/monitorperi.exe
```

O arquivo `.cargo/config.toml` já aponta o linker `x86_64-w64-mingw32-gcc`.

### Ferramentas de apoio

| Programa | Para que serve |
|---|---|
| `teste-cores` (`src/bin/teste-cores.rs`) | Passa o F87 pelas cores de fábrica 0 a 8, 6 segundos cada, para conferir a ordem das cores |
| `observar-f87` (`src/bin/observar-f87.rs`) | Mostra cada byte da configuração do F87 que muda quando você usa os atalhos do teclado. Foi assim que a luz lateral foi descoberta |
| `ferramentas/varredura` | Lista os aparelhos HID e Bluetooth, escuta os canais do fabricante e ajuda a descobrir qual receptor é de qual aparelho. Gera `relatorio-dispositivos.txt` |
| `ferramentas/varredura` → `teste-bateria` | Escuta os mouses e pergunta a bateria do teclado. Gera `relatorio-bateria.txt` |

```bash
cargo build --release --bin teste-cores
cargo build --release --bin observar-f87
cd ferramentas/varredura && cargo build --release
```

Feche o MonitorPeri antes de usar essas ferramentas, para os dois não disputarem o mesmo receptor.

## Bibliotecas usadas

- [`hidapi`](https://crates.io/crates/hidapi): conversa com os receptores USB (backend nativo do Windows)
- [`slint`](https://slint.dev): interface (winit + renderizador por software)
- [`tray-icon`](https://crates.io/crates/tray-icon): ícones e menus da bandeja
- [`tiny-skia`](https://crates.io/crates/tiny-skia): desenho dos ícones
- [`windows-sys`](https://crates.io/crates/windows-sys): APIs do Windows (Bluetooth, registro, área de trabalho, mutex)

## Créditos

Os protocolos dos aparelhos vieram destes projetos, além dos testes feitos com os aparelhos reais:

- Mouses Attack Shark: [iago-fragnan/attack-shark-x11-linux](https://github.com/iago-fragnan/attack-shark-x11-linux) (`docs/PROTOCOL.md`)
- Teclado Aula F87: [marcoslor/Aula-F87-Controller](https://github.com/marcoslor/Aula-F87-Controller) (`docs/PROTOCOL.md`)

## Próximos passos

- Bateria do headset Havit H4 pelo receptor (precisa de uma captura USB do app oficial)
- Nomes dos 5 efeitos da luz lateral do F87
- Avisos do Windows para bateria baixa
- DPI e taxa de atualização dos mouses
- Tela de configurações do próprio app
