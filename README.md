# GameBoost (Rust)

Reescrita em Rust do **GameBoostHD**: um `.exe` único, leve, sem janela e sem instalador, que prioriza jogos no Windows automaticamente.

**Novidades 0.3.0:** ícone na bandeja do sistema (tray) com pausar/retomar e encerramento limpo, validação de `config.toml` com avisos no log, testes unitários e ícone próprio embutido no `.exe`.

## O que faz
- **Detecta jogos** pelo nome do executável (`.exe`) e inicia uma sessão ativa.
- **Rebaixa apps em segundo plano** para prioridade `idle` (ou `below_normal`), ativa **EcoQoS** e reduz a **prioridade de memória** (`MEMORY_PRIORITY_VERY_LOW`).
- **Opcionalmente prioriza o jogo** (`boost_game = true`) subindo para `above_normal`.
- **Troca o plano de energia** para *High Performance* durante o jogo.
- **Configura o Wi-Fi** em *media streaming mode* e desliga o *background scan* enquanto o jogo está aberto.
- **Restaura tudo ao encerrar o jogo** (prioridade original, EcoQoS, memória, plano de energia e Wi-Fi), com tolerância (`exit_grace_secs`) para jogos que reiniciam o `.exe`.
- **Recuperação após crash:** se o processo for encerrado à força no meio de um jogo, o plano de energia e o *background scan* do Wi-Fi são restaurados na próxima inicialização.
- **Monitoramento contínuo:** processos abertos durante o jogo também são rebaixados, e o próprio `gameboost.exe` roda em `below_normal` + EcoQoS.

## Uso e opções de linha de comando

Basta executar `gameboost.exe` (roda em instância única com ícone na bandeja do sistema).

Pelo menu do ícone na bandeja (clique direito ou duplo clique), é possível ver o status atual (*Ocioso*, *Em jogo* ou *Pausado*), **Pausar / Retomar**, **Abrir config.toml**, **Abrir log** e **Sair** restaurando todas as configurações.

| Argumento | Efeito |
|---|---|
| `--install` | Adiciona o `gameboost.exe` à inicialização do Windows (`HKCU\...\Run`). |
| `--uninstall` | Remove o programa da inicialização do Windows. |
| `--no-adjust-power-profile` | Mantém o plano de energia atual (não muda para *High Performance*). |

## Configuração (`config.toml`)

Na primeira execução, o arquivo é criado em `%APPDATA%\gameboost\config.toml` e recarregado automaticamente sempre que for salvo (erros de sintaxe são registrados no log e o padrão é mantido).

| Chave | Padrão | Descrição |
|---|---|---|
| `poll_interval_ms` | `5000` | Intervalo de verificação quando ocioso (ms, mínimo `500`). |
| `active_poll_interval_ms` | `3000` | Intervalo durante o jogo para detectar novos processos (ms). |
| `exit_grace_secs` | `6` | Tempo de espera antes de restaurar após o jogo fechar. |
| `min_game_secs` | `5` | Tempo que o jogo precisa ficar aberto antes de ativar o modo jogo (`0` = imediato). Evita ativar por stubs de launcher ou crashes na abertura. |
| `high_performance_plan` | `true` | Ativa o plano *High Performance* durante o jogo. |
| `wifi_media_mode` | `true` | Ativa *media streaming mode* e desliga *background scan* no Wi-Fi. |
| `eco_qos` | `true` | Marca apps de fundo com EcoQoS. |
| `low_memory_priority` | `true` | Define prioridade de memória baixa para apps de fundo. |
| `background_priority` | `"idle"` | `"idle"` ou `"below_normal"`. |
| `boost_game` | `false` | Sobe a prioridade do jogo para `"above_normal"`. |
| `games` / `background` | *(embutidos)* | Substituem as listas padrão se definidos no `config.toml`. |
| `extra_games` / `extra_background` | `[]` | Adicionam executáveis às listas padrão sem apagá-las. |

## Arquivos locais

- **Configuração:** `%APPDATA%\gameboost\config.toml`
- **Log:** `%LOCALAPPDATA%\gameboost\gameboost.log` (rotacionado para `gameboost.log.1` ao ultrapassar 512 KB)
- **Estado de recuperação:** `%LOCALAPPDATA%\gameboost\state.txt` e `wifi.flag`

## Download e verificação (SHA256)

Cada release (aba *Releases* do GitHub) é compilada pelo GitHub Actions e traz:

- `gameboost.exe`
- `gameboost-vX.Y.Z-x86_64-windows.zip` (exe + README + `default_config.toml`)
- `SHA256SUMS.txt` com o hash dos dois arquivos acima

Para conferir no PowerShell:

```powershell
(Get-FileHash .\gameboost.exe -Algorithm SHA256).Hash.ToLower()
# compare com a linha de gameboost.exe em SHA256SUMS.txt
```

Ou, com `sha256sum` (Linux/WSL/Git Bash): `sha256sum -c SHA256SUMS.txt --ignore-missing`.

O hash também aparece no resumo da execução do workflow *Release*.

### Publicar uma release

1. Ajuste `version` em `Cargo.toml` (a tag precisa ser igual) e faça commit.
2. `git tag v0.3.1 && git push origin master --tags`
3. O workflow `.github/workflows/release.yml` roda os testes, compila com `--locked`, gera o zip e o `SHA256SUMS.txt` e cria a release.

O workflow `ci.yml` roda clippy (`-D warnings`), testes e build em todo push e pull request.

## Build e testes

Requer toolchain Rust para Windows (`x86_64-pc-windows-msvc` ou `-gnu`):

```powershell
cargo test
cargo build --release
```

Binário gerado em `target\release\gameboost.exe`.

## Notas
- Processos elevados (rodando como administrador) só são alterados se o GameBoost também rodar como administrador.
- A lista padrão de **apps de fundo** foi extraída do binário original do GameBoostHD; a de **jogos** é aproximada (o original possui 21 entradas na tabela em `0x4027b0`).
- O original também chama `SetSocketMediaStreamingMode`, que esta versão ainda não implementa.
