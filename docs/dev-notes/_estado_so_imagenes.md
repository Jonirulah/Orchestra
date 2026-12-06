# Estado: Second Opinion ve imágenes — rama so-imagenes

Brief: E:\_cache\briefs\so-imagenes.md. Worktree E:\Orchestra-wt\so-imagenes (desde release-049 f2bf194).
CARGO_TARGET_DIR=E:\_cache\orchestra-target-soimg.

## Criterio de hecho (del brief)
- Fase 0: vía de agy que funciona + respuesta real describiendo la imagen de prueba (texto «ZORRO AZUL 7319» + círculo rojo).
- `ask` real con images:[png] a un modelo de Google acierta texto y color (log con la cuenta).
- Tests: armado por proveedor (agy, codex doble, OpenAI servidor falso), topes, extracción de imágenes de transcripción Claude, dry_run.
- Paridad sin images igual; bundle al día; npm test, svelte-check 0/0, i18n:check, cargo test --bin orchestra verdes.
- Exe E:\Orchestra-release\dev\Orchestra-dev-so-imagenes.exe; CHANGELOG; commits locales.

## Hecho
0. FASE 0 agy (1.5.25, cuenta2 = E:\_cache\agy-prueba\cuenta2, modelo gemini-4-hydrogen-xhigh; sonda E:\_cache\soimg\probe.mjs,
   imagen E:\_cache\soimg\prueba.png 640x360 «ZORRO AZUL 7319» + círculo rojo):
   (a) bloques de imagen en stream-json RECHAZADOS por agy antes de llamar al modelo (0 tokens):
       anthropic → «stream input content block type "image" is not supported (only "text")»;
       gemini inline_data → «… type "" is not supported (only "text")»; openai image_url → «… "image_url" is not supported».
   (b) FUNCIONA: copiar a carpeta temporal + `--add-dir` + prompt «Abre con read_file la imagen <ruta>»: usó read_file
       y respondió «pone exactamente `ZORRO AZUL 7319` y el círculo es rojo.» (13,4k→613 tokens, SUCCESS). Vía elegida: (b).
   Config: modelos.json es Value en Rust (so_config_set guarda tal cual) → claves nuevas no se pierden.
   Fixtures de paridad sin imágenes → la paridad no cambia con session_images por defecto.

1. Servidor (server.mjs): params images + session_images en ask/ask_panel; prepararImagenes (magic bytes, topes,
   notas de lo descartado), copia a <tmp>/imagenes/imagen_k.ext; agy = --add-dir + read_file (cuenta «abrió n/m»);
   codex = `--image <f>` antes de --sandbox (flag visto en el binario 0.174.0, SIN PROBAR real); HTTP = partes image_url
   data URL y, si da HTTP 4xx que habla de image/vision, repite sin imágenes con aviso; modelo images:false → sin ellas
   con aviso. Transcripción Claude (tool_result + bloques image en mensajes) y Codex (input_image data URL) → «[imagen n]»,
   las últimas N base64 se envían. dry_run lista «imagen_k ← origen (tamaño, formato)» + descartadas.
2. REAL por el bundle (E:\_cache\soimg\llamar.mjs, datos E:\_cache\soimg\datos):
   - png sola, sin carpeta: «En la imagen pone «ZORRO AZUL 7319» y el círculo es rojo.» hydrogen, cuenta default
     (log: cuenta "default", imagenes 1, 13,9k→1,5k, 13,3 s, «abrió 1/1 imágenes»).
   - 4 formatos (png/jpg/webp/gif) + carpeta del repo (2 --add-dir): acertó las 4 palabras y colores
     (MANZANA verde, TIGRE azul, LIMON amarillo, CAFE morado), 25 s, «abrió 4/4».

## Pendiente
tests → commit → tarjeta/i18n → fase inglés+migración → baterías → exe → CHANGELOG → commit.

## Archivos tocados
-

## Añadido del coordinador (usuario: «que no esté todo en español, el programa es en inglés»)
Fase FINAL tras imágenes: todo Second Opinion en inglés (prompt, notas, errores, log, comentarios e identificadores de
server.mjs, scripts del addon), claves de config en inglés con MIGRACIÓN de las viejas (test), Rust y tarjeta igual,
prompt «Answer in the language of the question», paridad estructural (secciones/archivos/transcripción/tamaños ±5 %).
Criterio: grep [áéíóúñ¿¡] en addons/second-opinion/, src-tauri/addons/, second_opinion.rs = 0 (salvo lista de claves viejas).
Claves nuevas de imágenes ya en inglés: images_max (0-16, def 8), images_max_mb (1-20, def 5), session_images (0-8, def 3);
modelo images:false = solo texto.
