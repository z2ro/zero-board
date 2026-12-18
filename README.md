<p align="center">
  <img src="docs/logo.png" alt="Logo do zero-board" width="88" height="88">
</p>

<h1 align="center">zero-board</h1>

<p align="center"><strong>Um mouse e um teclado para todos os seus PCs.</strong><br>Leve o cursor até a borda da tela e ele passa para o PC ao lado.</p>

<p align="center">
  <a href="https://github.com/z2ro/zero-board/releases/latest/download/zero-board.exe"><strong>Baixar</strong></a> ·
  <a href="#instalar">Instalar</a> ·
  <a href="#usar">Usar</a> ·
  <a href="#compilar">Compilar</a>
</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Feito_em-Rust-dea584" alt="Feito em Rust"></a>
  <a href="https://github.com/z2ro/zero-board/releases/latest"><img src="https://img.shields.io/github/v/release/z2ro/zero-board?label=vers%C3%A3o&color=24292f" alt="Última versão"></a>
  <img src="https://img.shields.io/badge/Windows-0078d4" alt="Windows">
</p>

O zero-board é uma alternativa ao Mouse Without Borders do PowerToys, escrita em Rust direto sobre a API do
Windows. É um único `.exe`, sem instalador. Um PC fica com o mouse e o teclado, os outros se conectam nele, e o
cursor atravessa de uma tela para a outra como se fossem monitores do mesmo computador.

[Recursos](#o-que-ele-faz) · [Instalar](#instalar) · [Usar](#usar) · [Rede](#quando-a-rede-falha) · [Limites](#limites) · [Segurança](#segurança)

## O que ele faz

| Recurso | O que você consegue |
|---|---|
| **Borda da tela** | Passar o cursor de um PC para o outro só encostando na borda. |
| **Atalhos** | Pular direto para o PC 1, 2, 3... e desligar a passagem pela borda quando for jogar. |
| **Área de transferência** | Copiar em um PC e colar no outro: texto, imagens e arquivos de até 100 MB. |
| **Arrumar os PCs** | Arrastar uma caixa por PC na janela de configurações para dizer quem fica à esquerda e à direita. |
| **Protetor de tela** | Enquanto você usa um PC, impedir que o protetor de tela comece nos outros. |
| **Criptografia** | Tudo passa cifrado com uma chave de 256 bits, que só os seus PCs conhecem. |

## Instalar

Baixe o [`zero-board.exe`](https://github.com/z2ro/zero-board/releases/latest/download/zero-board.exe) da última
versão e faça isto:

1. Fixe o IP de cada PC (reserva de DHCP no roteador, ou IP estático no Windows).
2. No PC principal, abra o `zero-board.exe`. A janela de configurações já vem com uma caixa para este PC e uma
   chave nova. Digite o IP de cada outro PC e clique em **Adicionar IP**. Arraste as caixas para a posição de cada
   PC, da esquerda para a direita (os botões ◀ ▶ fazem o mesmo). Escolha o PC principal e clique em
   **Salvar e reiniciar**.
3. Clique em **Copiar chave** e passe a chave para os outros PCs. Ela não entra no histórico da área de
   transferência.
4. Em cada outro PC: copie o `zero-board.exe`, abra, monte a mesma fila de PCs, cole a chave, escolha o mesmo
   principal e salve.
5. Marque **Iniciar com o Windows** em cada PC (pede administrador).

Desligue o Mouse Without Borders antes: os dois usam a porta 15100 e capturam o mesmo mouse.

Todos os PCs precisam estar com a mesma versão do zero-board.

<details>
<summary><strong>Pelo terminal</strong></summary>

```powershell
.\zero-board init IP1 IP2
.\zero-board install
.\zero-board uninstall
.\zero-board run
```

Para outra porta, escreva o IP com ela: `192.168.0.11:25000`.

</details>

## Usar

Depois de instalado, as configurações abrem pelo ícone perto do relógio.

| Atalho | Efeito |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>F1</kbd>, <kbd>F2</kbd>... | No principal: vai para o PC 1, 2... |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>F12</kbd> | Liga e desliga a passagem pela borda (para jogos). |

Com **Não deixar o protetor de tela começar nos outros PCs** marcado, enquanto você usa um PC os outros não entram
no protetor de tela. Parou de usar todos, eles voltam ao normal. A opção vem desmarcada, vale depois de
**Salvar e reiniciar** e precisa estar marcada em todos os PCs. Um PC com ela desmarcada não avisa os outros nem é
mantido acordado.

O registro de conexão e erros fica em `%TEMP%\zero-board-IP.log`. As teclas digitadas nunca são registradas.

## Como funciona

Um PC é o **principal**: o que tem o mouse e o teclado. Os outros são **clientes** e se conectam nele; clientes
não falam entre si. O principal leva o cursor de um cliente para o outro e repassa a área de transferência.
Só o principal abre porta no firewall (TCP 15100, a mesma do Mouse Without Borders), e só para os IPs dos clientes.

## Quando a rede falha

- Sinal de vida a cada 1 s. Sem resposta por 4 s, a conexão é dada como morta e o cursor volta para o seu PC.
- Nova tentativa a cada 0,5 s, para sempre.
- O PC controlado solta sozinho as teclas que ficaram pressionadas.
- Mouse e teclado usam uma conexão, e a área de transferência outra, para que um arquivo grande não atrase o cursor.
- Se o principal cair, cada cliente volta a ser controlado pelo próprio mouse e teclado.
- Os ganchos de captura são refeitos a cada 5 s, caso o Windows os remova.

## Limites

- A tela de login, a tela de bloqueio e a tela escurecida do UAC não são controladas pelo outro PC. Isso exigiria
  um serviço do sistema.
- Os PCs ficam em uma única fila horizontal.
- Pastas não são copiadas, só arquivos.
- Só IPv4. O principal escuta só no IP dele.

## Segurança

A conexão usa Noise `NNpsk0` (Curve25519, ChaCha20-Poly1305) com uma chave aleatória de 256 bits: sem a chave
ninguém conecta nem lê o tráfego. Cópias marcadas como secretas por gerenciadores de senha não são enviadas.

## Compilar

```sh
cargo build --release   # no Windows
cargo test              # lógica e rede, no Windows ou no Linux
```

Cada merge na `main` é testado, compilado no Windows e publicado como uma nova versão em
[Releases](https://github.com/z2ro/zero-board/releases).
