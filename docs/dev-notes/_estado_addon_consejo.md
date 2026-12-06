# Estado: addon «Second Opinion» (antes «consejo»), fase 1 — rama addon-consejo

Brief: E:\_cache\briefs\addon-consejo.md. Worktree E:\Orchestra-wt\consejo-addon. CARGO_TARGET_DIR=E:\_cache\orchestra-target-consejo.

## Cambio de nombre (coordinador, a mitad de trabajo)
- Nombre visible: «Second Opinion» (es: subtítulo «Segunda opinión de otros modelos»).
- Servidor MCP registrado: `second-opinion`. NUNCA se toca una entrada `consejo` existente.
- Herramientas: consultar→`ask`, consejo→`ask_panel`. Parámetros en inglés (mapeo abajo).
- Variables/archivos: SECOND_OPINION_DATA_DIR, second-opinion.mjs, carpeta de datos addons/second-opinion.

## Requisitos añadidos por el coordinador (en orden de prioridad)
A. Cuentas de Google (agy) que usa el advisor: Default (llavero, sin variables) + `~\.antigravity-*` con `.geminintigravity-cli\`
   + carpetas manuales («Añadir carpeta…», validar). Casillas; cuota con `agy usage --json` (≤1/min/cuenta salvo a mano).
   Config en datos del addon: accounts [{id, dir|null, enabled, label}], por defecto solo Default.
   Servidor: usa solo las habilitadas, en orden; cuota agotada → siguiente; si se acaban, error con las probadas; log con id de cuenta.
   Prueba real: Default agotada + E:\_cachegy-prueba\cuenta2 habilitada → `ask` include_session:false responde con cuenta2 (log).
B. Registro `second-opinion` con casillas en cuentas de Claude/Codex/opencode Y de agy (agy mcp add/remove en su entorno, o
   escribir su mcp_config). Pruebas SOLO en cuenta2 / carpetas de E:\_cache; nunca la Default real; no tocar `unityMCP`.
   Sesión cuando llama agy: buscar vía limpia (≤20 pasos); si no, como include_session:false y decirlo.
C. Modelos desde la tarjeta: habilitado, nombre, proveedor (agy/OpenRouter/local), id, esfuerzo; ids de `agy models`;
   ask_panel por defecto y modelo por defecto de ask; max_kchars, tokens de salida, timeout; añadir/quitar;
   OpenRouter solo con clave en bóveda; local con URL base (vacía por defecto). Tests de validación.
UI: «Dónde está disponible» y «Qué cuentas de Google usa» bien separadas.

## Mapeo de parámetros (para la paridad)
modelo→model, modelos→models, pregunta→question, archivos→files, con_sesion→include_session,
carpeta→folder, sesion_id→session_id, esfuerzo→effort, max_kchars→max_kchars, solo_ver→dry_run.

## Decisiones (y por qué)
- Script incrustado en el exe (include_bytes) y extraído a <datos>/addons/second-opinion.mjs, como conpty_bundle.rs
  (precedente del repo; el exe de prueba es un solo archivo). En lugar de recurso de Tauri. Datos en <datos>/addons/second-opinion/.
- Solo cuentas de Claude en fase 1: la transcripción sale de CLAUDE_CONFIG_DIR/sessions; Codex/opencode no la tienen.

## Hecho
1. Servidor adaptado addons/second-opinion/server.mjs (+ plantilla modelos.default.json sin rutas personales).
   Núcleo heredado intacto (transcripción, limpieza, carpeta, árbol, construir, textos de info). Nuevo: datos en
   SECOND_OPINION_DATA_DIR, modelos con enabled, ask_default, rotación de cuentas agy/codex (cuota por `agy usage`
   cacheada en cuota.json ≤1/min; error de cuota → siguiente; modelo no disponible en la cuenta → siguiente),
   proveedor codex (`codex exec --sandbox read-only`, SIN PROBAR: Codex no está instalado en esta máquina),
   host agy/opencode → sin transcripción (lo dice), host codex → rollout de CODEX_HOME. SISTEMA sin «Godot»,
   responde en el idioma de la pregunta.
2. Bundle: `npm run addon:second-opinion` → src-tauri/addons/second-opinion.mjs (649 KB, esbuild, versionado;
   `addon:second-opinion:check` y un test comprueban que está al día).
3. scripts/second-opinion.test.mjs (en `npm test`): 7/7 (initialize+tools/list, apagado, dry_run, rotación con doble
   de agy, host agy, rollout de Codex con fixture, bundle al día). Plantado: rotación sin filtrar `enabled` y sin
   comprobar cuota → «✖ rotación…» (pass 6 fail 1); quitado → pass 7.
4. Paridad: scripts/second-opinion-paridad.mjs <server.mjs de consejo> → «paridad: 4/4 iguales» (ask con sesión,
   sin sesión con carpeta, con archivos y modelo sin herramientas, ask_panel con sesión). Plantado ([email]→[correo]
   en el bundle) → «2 DISTINTOS de 4».
5. Llamada real (bundle, include_session:false, E:\_cache\so-real): Default con 5 h al 0 % saltada por la caché de
   cuota; cuenta2 respondió «4» con hydrogen (4,7 s, 10,2k→488 tokens). Log: cuenta "cuenta2", saltadas
   ["default (5-hour quota at 0% …)"]. Ojo: cuenta2 solo tiene modelos Hydrogen (neon da «invalid model selection»):
   por eso «modelo no disponible» también rota.

## Pendiente
- Rust second_opinion.rs (escrito, sin compilar ni registrar en main.rs) + existing_def en write.rs + tests Rust.
- UI SettingsAddons + locales addons.ts + lib TS con validación de config y tests.
- e2e en exe aislado (USERPROFILE/HOME = E:\_cache\consejo-pruebas, ignoredDirs, temas apagados, mtimes antes/después).
- agy: registrar en cuenta2 (agy mcp add) y `agy mcp list`. Codex: no instalado → registro real imposible, apuntar.
- CHANGELOG, USER_GUIDE, baterías, exe dev.

## Fase 2 (no ahora)
Rotar entre cuentas de Antigravity de Orchestra según `agy usage --json` (USERPROFILE=<carpeta> +
AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1) cuando una tenga la cuota de 5 h agotada; necesita la rama antigravity fusionada.

## Archivos tocados
(ninguno)
