# Estado: soporte de Antigravity (`agy`), rama antigravity

Brief: E:\_cache\briefs\antigravity.md. Build: CARGO_TARGET_DIR=E:\_cache\orchestra-target-agy.

## Decisiones
- USERPROFILE cambiado en el proceso de powershell ROMPE el perfil: medido `USERPROFILE=E:\_cache\agy-tmp\vacia powershell -Command '$PROFILE'`
  -> `$PROFILE` vacío y `GetFolderPath(MyDocuments)` vacío (el perfil del usuario no se cargaría; `$HOME` pasa a la carpeta).
  Por eso el panel NO lleva USERPROFILE en su entorno: el -Command pone `$env:USERPROFILE` y `$env:AGY_CLI_FORCE_FILE_TOKEN_STORAGE`
  solo alrededor de `& agy` (try/finally los restaura). El panel sí lleva HOME (real) y ORCHESTRA_ACCOUNT.
- Estado + cuota en UNA llamada: `agy usage --json` (provider_status de antigravity devuelve veredicto + buckets en lista blanca).

## Hecho
(nada aún)

## Pendiente
Todo el brief (fases: backend Rust, front, tests, comprobación real, CDP, build).

## Archivos tocados
