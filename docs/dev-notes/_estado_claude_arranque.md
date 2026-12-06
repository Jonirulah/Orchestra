# Estado: opciones de arranque de Claude (rama claude-arranque)

Brief: E:\_cache\briefs\claude-arranque.md. Worktree E:\Orchestra-wt\claude-arranque. Target E:\_cache\orchestra-target-arranque.

## Fase 0 (HECHA 2026-11-24) — Claude Code 2.1.331, PTY real (pywinpty, E:\_cache\trust-test\probe.py)
Sonda: lanza claude.exe en ConPTY sin CLAUDE_*/ORCHESTRA_*/NO_COLOR heredados, busca el texto del diálogo y lo mata (o /exit).
- Cuenta por defecto (~/.claude.json): tiene projects["C:/"].hasTrustDialogAccepted=true → la carpeta personal NO pregunta (confianza heredada del padre). No vale para probar.
- Cuenta alpire (CLAUDE_CONFIG_DIR=.claude-alpire), carpeta personal, home=false: SALE el diálogo («This is your home folder, so Yes lasts for this session only»). Opción por defecto marcada: «No, exit» (no «Yes»).
- (a) projects["C:/Users/Jonirulah"].hasTrustDialogAccepted=true en .claude-alpire/.claude.json: NO sale el diálogo (llega al prompt en 1,3 s). Tras /exit limpio y tras matar el proceso la clave sigue en true. FUNCIONA.
- (a) carpeta nueva E:/_cache/trust-test/vacia1: sin clave sale el diálogo; con {hasTrustDialogAccepted:true} (entrada mínima, sin más campos) no sale. FUNCIONA (también en config limpia cfgX/cfgY).
- (b) CLAUDE_CODE_RELAUNCH_HOME_TRUST: formato «pid:huella»; pid = process.ppid en Windows (el padre de claude) y huella = fp(pid) (huella del proceso padre que calcula Claude); solo vale si cwd == home. Pensado para que Claude se relance a sí mismo; frágil (Orchestra lanza claude por PowerShell). NO probado: (a) ya funciona.
- (c) no hace falta; además el diálogo por defecto marca «No, exit»: mandar Enter SALDRÍA de Claude.
- Bloqueo de Claude para .claude.json: proper-lockfile, carpeta «<.claude.json>.lock» (mkdir), escribe con temporal + rename, JSON.stringify(j,null,2) sin salto final.
- Bypass: el aviso «Yes, I accept» lo decide yfe() = skipDangerousModePermissionPrompt en user|local|flag|policySettings. Probado con config limpia: --dangerously-skip-permissions sin --settings → SALE el aviso; con --settings {skipDangerousModePermissionPrompt:true} → NO sale, «bypass permissions on». Fu/TYt (solo user/policy) es para trabajadores en segundo plano, no para este diálogo.
- Subagentes: CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS por defecto 20 (JBt=20; el servidor puede subirlo hasta 64). CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION: valor por defecto NO encontrado en el binario.
- Tocado en cuentas: ~/.claude.json projects["E:/_cache/trust-test/vacia1"] (añadida); .claude-alpire/.claude.json projects["C:/Users/Jonirulah"].hasTrustDialogAccepted false→true (queda true; pendiente decidir si devolver a false al final).

- Más sondas (cuenta alpire): orden tipo Orchestra (powershell -NoExit -Command "& claude --settings … --mcp-config …") con la clave en true → sin diálogo; sin la clave → diálogo. La clave es por TEXTO EXACTO: «c:\users\jonirulah» y «c:\Users\Jonirulah» SÍ preguntan con la clave «C:/Users/Jonirulah»; la barra final no importa («C:\Users\Jonirulah\» no pregunta). Claude conserva mayúsculas tal cual se le da el cwd.
- Subcarpeta de repo git (repo1/sub) y worktree enlazado (wt1): con la clave de la propia carpeta no pregunta. vh(): la rama rootOnly no se da (cs() devuelve siempre false en 2.1.331); Ch() sube por los padres buscando una clave en true.
- DLt(): si la carpeta es de confianza pero hay fuentes de ajustes de proyecto sin aprobar, Claude puede volver a enseñar el diálogo; en las pruebas (home con .claude/settings.json con hooks) no salió.
- CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS: L.int({min:1,digitsOnly}). CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION: solo aparece en listas de nombres; no he encontrado quién la lea en 2.1.331.
- alpire home vuelto a false (19:38). Claves de prueba en alpire: E:/_cache/trust-test/{repo1/sub,repo1 (la puso Claude),wt1}.

## Mecanismo elegido: (a), con clave = cwd tal cual (\→/, sin barra final, . y .. resueltos, mayúsculas intactas). Escritura por empalme de texto (solo cambia «false»→«true» o inserta la entrada), con el candado mkdir «.claude.json.lock» de Claude, temporal + rename.

## Fase 1 (código) HECHA — sin commit aún
- Rust: src-tauri/src/claude_trust.rs (trust_key, set_trusted por empalme, candado, comando claude_trust_folder) + 7 tests; quota.rs (settings_json/prepare_in/quota_prepare con skip_bypass_prompt); main.rs; Cargo.toml serde_json raw_value.
- TS: claudelaunch.ts (+ .test.ts, 8 tests; plantados: quitar el trato en backup → 1 roja; bypass sin filtro de Claude/idempotencia → 2 rojas), settings.ts (claudeTrustFolder, claudeBypass, NEVER_IMPORTED_KEYS), backup.ts, terminals.ts (hooks launchArgs/beforeSpawn), store.svelte.ts, backend.ts, SettingsAgents.svelte, locales en/es (settingsAgents, store).
- Exportar: los dos interruptores NO salen en la copia (y al importar se conservan los actuales).
- npm test 820/820, svelte-check 0/0, i18n:check OK (3 avisos de texto fijo ya existentes).

## Fase 2 (comprobación) HECHA
- cargo test --bin orchestra: 421 ok, 0 fallos, 37 ignorados (antes hubo que compilar el exe de debug: vault::genera_y_lista_claves pide target/debug/orchestra.exe; en un target nuevo falla sin él, no es de esta rama).
- npm test 820/820 · svelte-check 0 errores 0 avisos · i18n:check OK.
- Build release: E:\Orchestra-release\dev\Orchestra-dev-arranque.exe (tauri build --no-bundle).
- E2E con Claude REAL (scripts/e2e-claude-arranque.mjs, HERRAMIENTA; cuenta .claude-alpire, panel en C:\Users\Jonirulah, instancia aislada, ventana minimizada, WebGL apagado para leer el DOM de xterm):
  - on: 11/11 (sin diálogo de confianza, «bypass permissions on», sin «Yes, I accept», orden «--dangerously-skip-permissions --settings …», SUB=7 y SES=33 en el entorno de claude, clave home=true, orchestra-settings.json con skipDangerousModePermissionPrompt y statusLine).
  - off: 11/11 (sale «Yes, I trust this folder», orden sin bypass, sin variables, clave sigue false).
  - FALLA antes: con E:\Orchestra-release\dev\Orchestra-dev.exe (sin la rama) en modo on: 9 de 11 en rojo (diálogo en pantalla, sin bypass, sin clave…).
  - El script deja la clave home de alpire en false al acabar (comprobado: trustAfterCleanup=false).
- Claves de prueba que quedan (inofensivas, carpetas de E:\_cache\trust-test): ~/.claude.json → E:/_cache/trust-test/vacia1; .claude-alpire → E:/_cache/trust-test/{repo1/sub, repo1, wt1}. Carpeta de pruebas y venv de pywinpty: E:\_cache\trust-test.

- Revisión (consejero): lock() podía dar vueltas sin fin si el «.lock» viejo no se dejaba quitar (archivo, carpeta llena, sin permiso). Arreglado: solo se repite sin pausa si remove_dir funcionó. Prueba nueva a_lock_that_cannot_be_removed_gives_up_in_time: con el fallo plantado se quedó colgada (>60 s, cortada a los 150 s); arreglada: 8/8 claude_trust en 0,21 s.
- UI manejada de verdad (scripts/e2e-claude-arranque-ui.mjs, HERRAMIENTA: clics y teclado por CDP, ventana fuera de pantalla): 10/10 (interruptores se guardan, 7 → fila en agentEnv, «abc» → aviso y no se guarda, vacío → quita la fila, bypass on/off reescribe orchestra-settings.json). Con el exe viejo falla (no existen los interruptores). Captura: E:\_cache\trust-test\e2e-ui\ajustes-agentes.png (bien maquetada).
- Exe final reconstruido tras el arreglo y el texto: e2e on 11/11, off 11/11, UI 10/10; npm test 820/820, svelte-check 0/0, i18n OK. Sin claude.exe huérfanos de las pruebas (los 8 vivos son del Orchestra del usuario).
- Limitación: la clave se escribe con el cwd tal cual; si Claude lo normaliza distinto (junction, subst, mayúsculas distintas), sale el diálogo (falla a lo seguro). El tipo de candado (carpeta mkdir) se dedujo del binario, no se vio a Claude usarlo.

## Decisiones
- Apagar «No preguntar…» no deshace las carpetas ya marcadas (lo dice el texto de ayuda).
- El bypass y la clave del aviso se calculan al lanzar; skipDangerousModePermissionPrompt va en orchestra-settings.json SOLO con el bypass encendido (se reescribe al cambiarlo). Con la captura de uso apagada no hay --settings: el aviso depende de los ajustes de la cuenta (las 8 del usuario ya tienen la clave).
- El panel de inicio de sesión MCP («Write-Host …; & claude») y Codex/opencode no reciben ni bypass ni confianza.
- Copias: los dos interruptores no se exportan y al importar (copia o JSON pegado) se conservan los actuales.
- CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION: llega al proceso (comprobado), pero en 2.1.331 no he encontrado quién la lee; el texto de ayuda dice «No todas las versiones de Claude Code la leen».

## Pendiente
- Nada. Commits locales en la rama claude-arranque (sin push).
