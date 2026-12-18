# zero-board

Um mouse e um teclado para vários PCs com Windows. Leve o cursor até a borda da tela e ele passa para o PC ao lado.
Compartilha também texto, imagens e arquivos copiados (até 100 MB).

## Instalar

1. Fixe o IP de cada PC (reserva de DHCP no roteador, ou IP estático no Windows). Veja o IP atual com `ipconfig`.
2. No primeiro PC, em um terminal na pasta do `zero-board.exe`, com os IPs da esquerda para a direita:
   `.\zero-board init 192.168.0.10 192.168.0.11`
3. Copie `zero-board.exe` e `zero-board.conf` para o outro PC. O `zero-board.conf` contém a chave: trate como senha.
4. Em cada PC: `.\zero-board install`. Cada PC se reconhece pelo próprio IP na lista.

Porta diferente: `192.168.0.11:25000`. Se um IP mudar, edite o `zero-board.conf` nos dois PCs e rode `install` de novo.
Desligue o Mouse Without Borders antes: os dois usam a porta 15100 e capturam o mesmo mouse.

Teste sem instalar: `.\zero-board run` (feche pelo ícone perto do relógio). Remover: `.\zero-board uninstall`.

## Usar

| Atalho | Efeito |
|---|---|
| Ctrl+Alt+F1, F2... | vai para o PC 1, 2... |
| Ctrl+Alt+F12 | liga/desliga a passagem pela borda (para jogos) |

Registro de conexão e erros: `%TEMP%\zero-board-IP.log`. As teclas digitadas nunca são registradas.

## Como se comporta quando a rede falha

- Sinal de vida a cada 1 s; sem resposta por 4 s, a conexão é dada como morta e o cursor volta para o seu PC.
- Nova tentativa a cada 0,5 s, para sempre.
- O PC controlado solta sozinho as teclas que ficaram pressionadas.
- Mouse/teclado e área de transferência usam conexões separadas.
- Os ganchos de captura são refeitos a cada 5 s, caso o Windows os remova.

## Limites

- Tela de login, tela de bloqueio e a tela escurecida do UAC não são controladas pelo outro PC: exigiriam um serviço do sistema.
- PCs em uma única fila horizontal. Pastas não são copiadas, só arquivos.
- Só IPv4. Firewall: porta TCP 15100, aceita só os IPs do `layout`; o PC escuta só no IP dele.

## Segurança

Noise `NNpsk0` (Curve25519, ChaCha20-Poly1305) com chave aleatória de 256 bits: sem a chave ninguém conecta nem lê o tráfego.
Cópias marcadas como secretas por gerenciadores de senha não são enviadas.

## Compilar

`cargo build --release` no Windows. Testes da lógica e da rede: `cargo test` (Windows ou Linux).
