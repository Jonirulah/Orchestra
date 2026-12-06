# Estado: soporte de Antigravity (`agy`), rama antigravity

Brief: E:\_cache\briefs\antigravity.md. Build: CARGO_TARGET_DIR=E:\_cache\orchestra-target-agy.

## Decisiones
- USERPROFILE cambiado en el proceso de powershell ROMPE el perfil: medido `USERPROFILE=E:\_cache\agy-tmp\vacia powershell -Command '$PROFILE'`
  -> `$PROFILE` vacío y `GetFolderPath(MyDocuments)` vacío. Por eso el panel NO lleva USERPROFILE: el -Command pone
  `$env:USERPROFILE` y `$env:AGY_CLI_FORCE_FILE_TOKEN_STORAGE` solo alrededor de `& agy` (try/finally los restaura).
  El entorno del panel lleva HOME (real, = carpeta madre de la cuenta) y ORCHESTRA_ACCOUNT. Default: nada.
- Estado + cuota en UNA llamada: `agy usage --json` (provider_status de antigravity devuelve veredicto + buckets en lista blanca).
- Ruta de agy resuelta en provider_detect (PATH, luego %LOCALAPPDATA%\agy\bin\agy.exe) y usada por panel y estado; sin ruta,
  el -Command la resuelve igual en PowerShell.
- Refresco: al arrancar + tic de 60 s que refresca la cuenta que lleve > clampIntervalMin(usageQueryMin) sin consultar; mínimo
  automático 60 s/cuenta (AGY_MIN_GAP_MS); a mano (Comprobar, botón refrescar de la barra) sin mínimo; y al dejar de correr
  agy.exe en un panel de la cuenta (agyEnded en pollOnce).
- MCP: cuentas Antigravity fuera de sidebarEntries (sin columna); mcpsync.paneKind -> 'shell'. Consumo: pestaña «Antigravity» desactivada («pronto»), como Codex/opencode.

## Hecho (commits 47c5b0b backend, 48eeeb6 front, + docs/e2e)
- Backend providers.rs: detect (agy exe + ~/.gemini si tiene antigravity-cli), valid_account_dir/prepare `.antigravity-x`,
  agy_env, agy_status_with, parse_agy_usage (+rfc3339_secs), run_capture_exe. agents.rs detect_plain: agy.exe exacto.
- Front: Provider 'antigravity' en model/providers/accountview/ctxitems/AgentTree/autocompact/consumo/demodata/backend;
  AccountDialog (textos + límites), SettingsAccounts y Sidebar con AgyBars.svelte; RESERVED_ENV + USERPROFILE/AGY_*.
- Comprobado contra agy REAL (test #[ignore] agy_real, ORCH_AGY_SIGNED=E:\_cache\agy-prueba\cuenta2):
  cuenta2 signedIn [Gemini weekly rem=1]; carpeta vacía notSignedIn; Default signedIn [Gemini weekly 0.7496, Gemini 5h 0,
  Claude/GPT weekly 1 (sin ventana), Claude/GPT 5h 1].
- npm test 819/819; svelte-check 0/0; i18n:check OK.

- Final: npm test 819/819; svelte-check 0 err/0 warn (308 archivos); i18n:check OK; cargo test --bin orchestra 422 ok/0 fallos/39 ign.
  (vault::genera_y_lista... falla si el exe debug no está compilado: `cargo build` antes; no es de esta rama.)
- E2E en exe aislado (scripts/e2e-antigravity.mjs, HERRAMIENTA; ventana oculta y movida a -20000,-20000 con
  E:\_cachegy-e2e-tools\winpos.exe, ORCH_E2E_OFFSCREEN): 
  - `fake` (agy FALSO E:\_cachegy-e2e-toolsgy.exe, vuelca su entorno): 13/13 checks. Crear «Zzprueba» desde el diálogo crea
    ~\.antigravity-zzprueba (borrada al final); login agy con USERPROFILE=carpeta, HOME=casa, AGY=1, sin args; al matar agy se
    repite `agy usage`; Default sin AGY ni USERPROFILE de cuenta; barras «Gemini 5h 60% / 7d 10%» en la barra lateral.
  - `real` (agy REAL, Default): 5/5. Barras «Gemini 5h 100% 23m · Gemini 7d 25% 6d 19h · Claude/GPT 5h 0% · 7d 0%»; entorno del
    agy real (sysinfo, test #[ignore] env_of_pid): USERPROFILE/HOME reales, sin AGY_CLI_FORCE_FILE_TOKEN_STORAGE.
  - Medido: con USERPROFILE cambiado al exe, WebView2 NO abre el puerto CDP; con la ventana oculta (SW_HIDE) los terminales no arrancan.
- Docs: CHANGELOG [Unreleased], README/README.es (línea «sin publicar»), docs/SECURITY.md (sección Antigravity). Sin bump.
- Exe: E:\Orchestra-release\dev\Orchestra-dev-antigravity.exe (release, custom-protocol, de b4d9e43).

## Incidente e2e (2026-12-06 07:40:58)
- La 1.ª e2e `fake` corrió con el USERPROFILE real y estado nuevo: detectó las ~/.claude* y syncClaudeThemeOff DEVOLVIÓ el tema
  (theme custom:orchestra-terminal -> "dark", borrando .orchestra-theme.json) en .claude, .claude-alpire, .claude-claude-supra,
  .claude-ellisce y .claude-samchy. Revertirlo lo bloqueó el clasificador: queda para el usuario/padre (o el Orchestra instalado lo
  vuelve a poner al sincronizar temas). Arreglado en el script: ignoredDirs = todas las ~/.claude*; re-ejecución sin tocar settings.json.
- agyEnded ahora fuerza solo si la cuenta no tenía sesión (login); con sesión respeta 60 s. Prueba NEGATIVO en e2e: FALLA con el exe
  de 48eeeb6 (1 llamada extra) y PASA con el de b4d9e43 (0); e2e fake 15/15, settings.json de Claude sin tocar. agy falso ahora dice «Please sign in» hasta que se ejecuta a secas.

## Sin probar
- Iniciar sesión de verdad en una cuenta nueva con agy (no hay navegador). Cuenta con carpeta en la UI con agy real (solo vía cargo agy_real).

## Archivos tocados
src-tauri/src/{providers.rs,providers/tests.rs,agents.rs}; src/lib/{model,providers,store.svelte,backend,accountview,agentenv,
mcpcols,mcpsync,ctxitems,autocompact,consumo,demodata}.ts + tests; src/components/{AccountDialog,SettingsAccounts,Sidebar,
AgentTree,AgyBars(nuevo)}.svelte; locales en/es (dialogs, sidebar, consumo, palette, providers); scripts/i18n-ui-switch.test.mjs.
