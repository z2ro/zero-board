# zero-board

Um mouse e um teclado para vários PCs com Windows. Leve o cursor até a borda da tela e ele passa para o PC ao lado.
Compartilha também texto, imagens e arquivos copiados (até 100 MB).

## Como funciona

Um PC é o **principal**: o que tem o mouse e o teclado. Os outros são **clientes** e se conectam nele;
clientes não falam entre si. O principal leva o cursor de um cliente para o outro e repassa a área de transferência.
Só o principal abre porta no firewall (TCP 15100, a mesma do Mouse Without Borders), e só para os IPs dos clientes.

## Instalar

1. Fixe o IP de cada PC (reserva de DHCP no roteador, ou IP estático no Windows).
2. No PC principal, abra o `zero-board.exe`. A janela de configurações já vem com uma caixa para este PC e uma chave nova.
   Digite o IP de cada outro PC e clique em **Adicionar IP**. Arraste as caixas para a posição de cada PC, da esquerda
   para a direita (os botões ◀ ▶ fazem o mesmo). Escolha o PC principal e clique em **Salvar e reiniciar**.
3. Clique em **Copiar chave** e passe a chave para os outros PCs (ela não entra no histórico da área de transferência).
4. Em cada outro PC: copie o `zero-board.exe`, abra, monte a mesma fila de PCs, cole a chave, escolha o mesmo principal e salve.
5. Marque **Iniciar com o Windows** em cada PC (pede administrador).

Depois, as configurações abrem pelo ícone perto do relógio. Pelo terminal também funciona: `.\zero-board init IP1 IP2`,
`.\zero-board install`, `.\zero-board uninstall` e `.\zero-board run`.
Porta diferente: `192.168.0.11:25000`. Desligue o Mouse Without Borders antes: os dois usam a porta 15100 e capturam o mesmo mouse.

## Usar

| Atalho | Efeito |
|---|---|
| Ctrl+Alt+F1, F2... | no principal: vai para o PC 1, 2... |
| Ctrl+Alt+F12 | liga/desliga a passagem pela borda (para jogos) |

Registro de conexão e erros: `%TEMP%\zero-board-IP.log`. As teclas digitadas nunca são registradas.

Com **Não deixar o protetor de tela começar nos outros PCs** marcado, enquanto você usa um PC os outros não entram
no protetor de tela, não apagam a tela e não suspendem. Parou de usar todos, eles voltam ao normal. Vem desmarcado e
vale depois de **Salvar e reiniciar**. Fica no `zero-board.conf` (`awake = on`): marque em todos os PCs, que precisam
estar com a mesma versão do zero-board. Um PC com ele desmarcado não avisa os outros nem é mantido acordado.

## Como se comporta quando a rede falha

- Sinal de vida a cada 1 s; sem resposta por 4 s, a conexão é dada como morta e o cursor volta para o seu PC.
- Nova tentativa a cada 0,5 s, para sempre.
- O PC controlado solta sozinho as teclas que ficaram pressionadas.
- Mouse/teclado e área de transferência usam conexões separadas.
- Se o principal cair, cada cliente volta a ser controlado pelo próprio mouse e teclado.
- Os ganchos de captura são refeitos a cada 5 s, caso o Windows os remova.

## Limites

- Tela de login, tela de bloqueio e a tela escurecida do UAC não são controladas pelo outro PC: exigiriam um serviço do sistema.
- PCs em uma única fila horizontal. Pastas não são copiadas, só arquivos.
- Só IPv4. O principal escuta só no IP dele.

## Segurança

Noise `NNpsk0` (Curve25519, ChaCha20-Poly1305) com chave aleatória de 256 bits: sem a chave ninguém conecta nem lê o tráfego.
Cópias marcadas como secretas por gerenciadores de senha não são enviadas.

## Compilar

`cargo build --release` no Windows. Testes da lógica e da rede: `cargo test` (Windows ou Linux).
