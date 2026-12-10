<p align="center">
  <img src="assets/icon.png" alt="Logo de Orchestra" width="96" height="96">
</p>

<h1 align="center">Orchestra</h1>

<p align="center">
  Un gestor de terminales, SSH y agentes de IA para Windows.<br>
  <a href="README.md">Read in English</a>
</p>

<p align="center">
  <a href="LICENSE"><img alt="Licencia: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Plataforma: Windows" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D4.svg">
  <img alt="Versión 0.6.2" src="https://img.shields.io/badge/version-0.6.2-orange.svg">
</p>

Orchestra coloca tus terminales en una cuadrícula ajustable a la derecha y, a la izquierda, una barra lateral con tus cuentas de
Claude Code / Codex / Antigravity / opencode, tus hosts SSH, tus shells locales y, en directo, lo que está haciendo cada agente de IA. Está hecho con
Tauri 2 (Rust), Svelte 5 y xterm.js: un ejecutable de unos 23 MB, sin Electron.

![Ventana principal de Orchestra (datos de demostración)](docs/screenshots/overview.png)

> Las capturas de este repositorio están hechas en el **modo demo** integrado (datos falsos, sin backend). Orchestra es un proyecto
> joven: lee [Estado y limitaciones conocidas](#estado-y-limitaciones-conocidas) antes de fiarte de una función.

## Por qué Orchestra

- **Varias suscripciones de IA, una sola ventana.** Ten todas las cuentas de Claude que tengas (y también de Codex, Antigravity u opencode), mira
  cuánta cuota queda en cada ventana de 5 horas / 7 días y abre un terminal con la cuenta correcta con un clic.
- **Agentes que puedes vigilar.** La barra lateral muestra cada agente en marcha (estado, herramienta actual, tamaño de contexto,
  cuenta atrás de la caché del prompt, tareas, subagentes, tokens). Haz clic en un subagente para seguir su transcripción en directo.
- **Terminales que sobreviven.** El backend en Rust es el dueño de los procesos: al cerrar la ventana, Orchestra se oculta en la
  bandeja y tus sesiones siguen funcionando.
- **SSH sin fricción.** Usa el `ssh.exe` del sistema, así que tus claves, ssh-agent, `~/.ssh/config` y `ProxyJump` funcionan tal
  cual, y añade una bóveda de contraseñas, reconexión automática y una insignia de latencia.
- **Claro con la privacidad.** Sin telemetría; aparte de SSH, Orchestra por sí mismo solo busca actualizaciones (se puede apagar) y, si los activas,
  consulta tu uso a Anthropic o manda las consultas de Second Opinion a los asesores que elijas. Mira
  [Seguridad y privacidad](#seguridad-y-privacidad).

## Super Intelligence: tu agente lo discute con otros modelos

> **Novedad de la 0.6.0.** El addon Second Opinion ya no es una pregunta suelta: tu agente mantiene una
> **conversación** con asesores de otras familias de modelos (Gemini, GPT, Claude, un modelo local) y un **panel de ellos
> debate entre sí**, todo con las suscripciones que ya tienes.

- **Responde.** Cada consulta devuelve un id de hilo. Con `follow_up` el agente contesta al asesor en la misma conversación:
  rebate una afirmación con pruebas del código, le manda los datos que pidió (cada asesor acaba con
  *"What I need from the agent:"*) o le abre una carpeta del proyecto que ahora puede leer. A los asesores se les pide que
  cambien de opinión solo ante pruebas, y que lo digan cuando lo hagan.
- **Una conversación por sesión.** Por defecto (`context: "continue"`) una consulta nueva al mismo modelo sigue el hilo de
  esta sesión con él: solo se envía lo que ha pasado en la sesión desde la última consulta, no toda la transcripción otra vez.
  El agente elige otro modo cuando importa: `"fresh"` empieza una conversación nueva con toda la transcripción (cuando el
  asesor ya se ha casado con una postura, cambia el tema o antes de dar por terminado algo importante) y `"blind"` no manda
  ni transcripción ni plan: el asesor recibe la pregunta, los archivos, todo lo que ha cambiado en el repositorio desde un
  commit base (commits, cambios sin confirmar y archivos nuevos; `base_ref` fija la base) y tu propia petición, copiada por
  Orchestra palabra por palabra (para verificar un cambio terminado o cuando el problema puede ser el propio enfoque del
  agente). El esfuerzo del agente decide el modo por defecto: con `max`
  cada consulta es nueva y un miembro del panel va a ciegas; con `xhigh` el hilo empieza de nuevo tras 6 turnos (se puede
  cambiar). Cada respuesta dice qué modo se usó y por qué. Si la sesión se compactó, el hilo caducó o la sesión ha crecido
  demasiado desde la última consulta, empieza un hilo nuevo solo y lo dice.
- **Papeles.** `role` (o `roles` por modelo en un panel): `red_team` busca el contraejemplo más pequeño que rompe la
  propuesta; `oracle` escribe los invariantes y casos límite que debe cumplir una solución correcta antes de mirar el código
  (dos llamadas: la primera solo recibe el problema).
- **Un panel que discute.** `ask_panel` pone todos sus modelos en un solo hilo; sin `models` pregunta a dos familias de modelos
  distintas siempre que haya dos que funcionen, y lo dice cuando solo hay una. `follow_up` con `cross: true` le da a cada uno
  la última respuesta de los demás sin sus nombres (*Advisor A/B*): tiene que decir qué está mal o falta en ellas y si cambia
  su veredicto. `rounds: 1` hace ese cruce solo (2 o 3 únicamente si pides más) y devuelve todas las rondas. Un asesor también
  puede sugerir `Ask <model>:` para que otra familia revise un punto concreto.
- **Tan a fondo como pidas, y dice lo que hizo.** Con esfuerzo `xhigh` / `max` los asesores no tienen límite de longitud, pueden
  leer y buscar más y reciben el nivel de esfuerzo real allí donde su proveedor lo admite. Cada consulta empieza con una línea
  que se puede contar: `[context_used=blind by=agent] families=2 answered=2 failed=0 cross=1 truncated=0 avail=2 delta=3` (las
  familias que respondieron, los fallos, si se cruzaron respuestas, si se recortó algo, cuántas familias se pueden consultar
  ahora y cuántos archivos del cambio recibió de verdad un asesor a ciegas) y luego el esfuerzo que se mandó de verdad. Una
  consulta a ciegas sin nada que enseñar dice `NO DELTA SENT` y por qué (si el cambio ya está en un commit: pasa `base_ref` =
  el commit anterior).
- **Menos de ti en lo que se manda.** Un filtro de privacidad quita claves, tokens, contraseñas (los valores entre comillas
  enteros, y los bloques PEM privados también dentro de un diff) y correos, y escribe la carpeta de usuario (se escriba como se
  escriba) y los nombres de las carpetas de cuenta de los agentes como `~` / `.claude-[account-1]`. Los archivos nuevos sin
  seguimiento tienen tope, y los que suelen guardar secretos no se mandan nunca: archivos `.env`, `auth.json`, el
  `export_presets.cfg` de Godot, `.aws/`, `.ssh/`, archivos de claves y otros que enumera la guía. Los asesores por CLI siguen
  recibiendo la ruta real de la carpeta, y el nombre de usuario suelto, fuera de una ruta, no se filtra.
- **Hilos que se vuelven a encontrar.** La herramienta `threads` lista los hilos de la sesión (modelos y turnos, edad, carpeta,
  tema). Se guardan 14 días.
- **Modo en segundo plano opcional.** Con **Ajustes → Addons → Second Opinion → Consultas en segundo plano**, los agentes que
  admiten tareas MCP siguen trabajando mientras dura la consulta y reciben la respuesta después; cancelar una consulta para el
  proceso del modelo.
- **Cada asesor comprueba el código por sí mismo.** Todos pueden leer y buscar en la carpeta del proyecto, solo lectura: los
  modelos de Antigravity con `read_file` y el buscador de Orchestra, Claude con Read/Grep/Glob, Codex en su sandbox de solo
  lectura y, ahora, los modelos de estilo OpenAI (OpenRouter, OpenAI, un servidor local) con un bucle de herramientas
  `read_file`, `list_dir`, `grep` y `glob` encerrado en esa carpeta (sin escribir ni ejecutar; secretos y salidas por `..` o
  uniones, rechazados). El bucle para a las 20 rondas, 400 KB de salida de herramientas o 0,50 $ por consulta (60 rondas, 1,2 MB y 2 $
  con esfuerzo `xhigh` / `max`; todo configurable, bajo topes fijados en el código); un modelo sin herramientas responde con
  lo enviado y la cabecera lo dice. La cabecera y el registro cuentan
  rondas, archivos leídos, búsquedas, tokens en caché y coste.
- **Sabe qué asesores funcionan.** Una comprobación mira, por proveedor y cuenta, si la CLI está instalada (y es reciente), si
  hay sesión iniciada, cuánta cuota o saldo queda, qué modelos ofrece de verdad la cuenta y qué puede hacer el asesor en la
  carpeta. **Ajustes → Addons → Second Opinion** muestra una fila por proveedor con un punto de estado, el detalle y el arreglo,
  y si el bloqueo de escritura de cada cuenta se comprobó con una prueba en vivo; la herramienta `providers` da lo mismo a los agentes. Un modelo roto se rechaza de entrada con el motivo (o, si lo permites,
  se sustituye por uno de otro proveedor) en vez de fallar a mitad de consulta.

Pruebas reales, 2026-12-08 (tokens por turno: entrada nueva y, aparte, la parte leída de la caché del proveedor):

| Qué | Primera llamada | Turno siguiente |
|---|---|---|
| Neon (Antigravity) recuerda una palabra clave del primer turno | 6,0 s · 10,1k | seguimiento: 5,4 s · 2,5k (+8,0k en caché) |
| Neon revisa código y luego responde a un seguimiento | 262 s (leyó los archivos) | seguimiento: 56 s, 0 archivos leídos |
| Panel Argon + Neon, luego `cross` | 15 s / 28 s · 11,0k / 10,1k | 15 s / 30 s · 3,7k (+9,0k en caché) / 4,7k (+8,0k en caché) |
| Neon, sesión de 83k caracteres, luego dos `continue` | 13,1 s · 26,8k (+8,4k en caché) | 11,1 s y 5,6 s · 27,7k y 29,7k (+8,8k / +8,0k en caché) |
| GPT 6 Luna (OpenRouter), sesión de 96k tokens | 2,4 s · 96k tokens · 0,012 $ | seguimiento: 95 nuevos (+96,5k en caché) · 0,0011 $ |
| Neon, revisión `blind` de un cambio sin commit | | 29,5 s: leyó el archivo, encontró un fallo con valores falsy, no vio transcripción |
| GPT 6 Luna, bucle de herramientas en un proyecto pequeño | 2,1 s · 1,9k→89 tokens · 0,0003 $ · 1 ronda, leyó 2 archivos, `archivo:línea` correcto | |

En un panel sobre servidor autoritativo frente a lockstep para 200 zombis en un juego cooperativo de Godot, `cross` hizo que
cada modelo atacara la respuesta del otro: Argon vio que el único `PackedByteArray` por tick de Neon (1,6-2,4 KB) supera el MTU
de ~1200 bytes y se fragmenta, los dos señalaron que al otro se le había pasado la compensación de latencia y Neon, rebatido con
pruebas, retiró una sospecha que había planteado. En el panel más pequeño de la tabla (cooperativo de 4 jugadores), `cross` hizo
que Argon añadiera lo que a Neon se le pasó: repetir las entradas recientes en cada paquete UDP para que un paquete perdido no se
coma un disparo o un salto.

**El coste, sin maquillar:** un seguimiento o un `continue` es **más rápido** (el asesor no vuelve a leer el proyecto ni a
rehacer su razonamiento) y casi siempre **más barato**: los modelos HTTP (OpenAI, OpenRouter) y Claude leen los turnos
anteriores de su caché (GPT 6 Luna, arriba: una décima parte del precio). La caché de Antigravity no está garantizada: en una
prueba sirvió 30k de una conversación de 32k y en otra solo su propio prefijo de ~8k, así que cada turno volvió a pagar la
conversación. Una conversación que sigue arrastra además la opinión anterior del asesor; `fresh` y `blind` son
independientes, y pagan todo el contexto otra vez.

### Modo Super Intelligence: la consulta ocurre sin que la pidas

Second Opinion solo sirve si el agente se acuerda de usarlo. El **modo Super Intelligence** hace que Orchestra lo compruebe, por
terminal: pulsa **SI** en la cabecera de un terminal de Claude Code (o de uno de Codex o Antigravity con sus hooks activados,
experimental: ver más abajo) y elige un nivel (o pon uno por defecto para todos los terminales, o por cuenta, en
**Ajustes → Addons → Second Opinion**).

- **Cuándo salta.** Por defecto solo cuando un turno tiene **riesgo**: ha tocado una ruta sensible (`**/net/**`,
  `**/anticheat/**`, `**/vault/**`, `**/physics/**`, autenticación, migraciones, scripts de publicación; la lista la editas tú),
  el cambio es grande (150 líneas o 6 archivos o más, por defecto), la misma prueba o compilación ha fallado dos veces seguidas,
  o el agente va a lanzar subagentes o lleva un trabajo largo. Una pregunta, un renombrado o una errata nunca se retienen. El
  otro ajuste, **cada turno que cambia archivos**, cuesta una consulta en cada edición.
- **Qué hace.** Hooks de Claude Code que Orchestra añade a las sesiones que lanza (con su propio archivo de `--settings`; los
  ajustes de tu cuenta no se tocan). Si un turno que ha saltado termina sin consulta, se devuelve al agente **una vez** con el
  motivo; lanzar agentes se rechaza **una vez** hasta que se haya consultado el plan. Nunca entra en bucle: a la segunda deja
  terminar, y si algo falla el hook deja pasar. Los terminales de Codex y Antigravity llegan a las mismas comprobaciones con
  sus propios hooks (más abajo).
- **Qué cuenta.** Una consulta solo cuenta si un asesor
  **respondió** (un error, o un panel en el que no respondió nadie, no cuenta) y solo si llegó **después del último cambio de
  código** del turno: una edición, un comando de shell que escribe un archivo o un subagente que vuelve habiendo cambiado código.
  Si se cambia código después de consultar, toca otra consulta. Un *debate* necesita respuestas de **dos familias de modelos**;
  si Second Opinion solo tiene una, el nivel se puede cumplir y el indicador dice *una sola familia*. En *max*, «en frío» es
  `blind` y nada más, y un asesor a ciegas al que no se le mostró ningún archivo (`delta=0`, casi siempre porque los cambios ya
  estaban en un commit) no cuenta si el turno cambió código. El hook comprueba las respuestas (quién respondió, qué familias, a
  ciegas o no, cuándo); la ronda cruzada y lo que dice un seguimiento se le piden al agente, no se comprueban.
- **El árbol de trabajo.** En un repositorio git el hook mira también los archivos: anota el árbol de trabajo (HEAD, y tamaño y
  hora de cada archivo que lista `git status`) al enviar el mensaje, al preguntar a un asesor y al terminar. Una consulta cuenta
  solo si ningún archivo de código cambió después de hacerla, lo haya cambiado lo que sea (una shell, un script, un formateador,
  una herramienta MCP, un subagente); un `git commit` de lo revisado no es un cambio. Los archivos que el turno cambió así
  cuentan como señal de riesgo igual que las ediciones. No sabe quién escribió un archivo: otro agente, una compilación o tú
  escribiendo en el mismo árbol de trabajo durante el turno también cuentan.
- **Qué no ve.** Fuera de un repositorio git, archivos ignorados, más de 5000 rutas cambiadas, o sin git o con git tardando más
  de 2 s: entonces solo cuenta la transcripción y los cambios hechos con un script o una herramienta MCP no se ven. Los
  terminales de Codex y Antigravity le pasan la llamada al asesor a través de sus adaptadores (experimental, sin probar en
  vivo). Retiene un turno una vez; la segunda lo deja pasar y lo marca como sin validar.
- **Sus propios archivos.** En un terminal con los hooks del modo (Claude Code; Codex y Antigravity a través de sus adaptadores) se
  rechaza escribir en las carpetas `si`, `bin`, `guard` y `agent-hooks` de
  Orchestra, también desde subagentes, para que el agente no pueda apagar el modo editando sus ajustes. Leerlas sí se puede.
  Para la escritura obvia (herramientas de archivos, redirecciones, `rm`, `mv`, `Set-Content`…), no todos los rodeos: no es un
  sandbox.
- **Qué ves.** Una segunda línea bajo el estado del terminal: `SI · debate · riesgo: diff grande · 1 en este turno · 4 en la
  sesión · consultado`, también en el árbol de agentes, con aviso cuando queda poca cuota de Google para los asesores. Cuando el
  hook dejó seguir un turno sin la consulta que pide su nivel (nunca la pide dos veces), la línea dice **sin validar** hasta que
  responda una consulta que cumpla el nivel, y queda en el registro del hook. Flota sobre el terminal, así que nada cambia de tamaño. Tu
  propia statusline recibe el nivel en `ORCHESTRA_SI_LEVEL`.

| Nivel | Qué debe hacer el agente cuando salta | Qué cuesta por turno que salta |
|---|---|---|
| **consult** | Preguntar a un asesor. Él decide si sigue el hilo de la sesión o pregunta a ciegas | 1 respuesta de asesor: unos 10-30 s; la entrada es la sesión hasta ese momento (los 10k-100k tokens de la tabla de arriba) |
| **debate** | Un panel respondido por dos familias de modelos (la ronda cruzada se pide, no se comprueba) | 2 respuestas por modelo del panel (con dos modelos, 4), 1-2 min; la ronda cruzada reenvía el hilo |
| **max** | Un debate, al menos un asesor preguntado **a ciegas** al que se le mostró el cambio (solo el diff y tu petición, sin el relato del agente) y un seguimiento respondido (se le pide al agente que responda ahí cada objeción con pruebas; el hook comprueba que el seguimiento se respondió, no lo que dice) | Un debate más una consulta a ciegas y un turno de seguimiento: 6 respuestas de asesor o más, 2-4 min o más si los asesores leen el proyecto |

Viene **apagado**. Con qué agentes funciona sale de lo que pueden hacer los hooks de cada uno, y Ajustes los enumera: un
terminal cuyo agente no puede retener el final de un turno muestra el modo como no disponible en vez de fingirlo, y los hooks
hechos con la documentación de un agente y que aún no se han visto funcionar llevan la etiqueta *experimental (sin verificar en
vivo)*. El modo no hace buena una consulta floja; garantiza que la hay cuando el turno la pide, y que puedes ver que la hubo, o
que no. En **max**, el asesor a ciegas puede ser uno que Second Opinion eligió por su cuenta (con esfuerzo `max` un miembro del
panel va a ciegas): el hook lee la etiqueta `[context_used=…]` que lleva cada respuesta y, junto a ella, los contadores de quién
respondió (`families=`, `answered=`). Una respuesta de un Second Opinion anterior, sin esos contadores, no puede demostrar dos
familias, así que no cumple *debate* ni *max*.

Los **terminales de Codex** pueden recibir el modo y las reglas de guarda mediante los hooks del propio Codex (Ajustes →
Addons → *Hooks en terminales de Codex*, apagado por defecto). Es *experimental (sin verificar en vivo)*: está hecho a
partir de la documentación y el código fuente de Codex y todavía no se ha ejecutado contra un Codex instalado. Orchestra pasa los
hooks en la línea de comandos del terminal y no edita nada de tu configuración de Codex; lo que no puede retener aparece como
*sin validar*. `scripts/e2e-si-codex.mjs` es la comprobación que hay que pasar cuando Codex esté instalado (ver la
[guía de usuario](docs/USER_GUIDE.md#codex-terminals-hooks-experimental-not-verified-live)).

Los **terminales de Antigravity** también pueden recibirlos, mediante un pequeño plugin para la CLI agy que instalas por cuenta
(Ajustes → Addons → *Antigravity: hooks de Orchestra*; **Quitar** deja la configuración byte a byte como estaba). Solo responde
en los terminales que abre Orchestra. También es *experimental (sin verificar en vivo)*: una sesión real de agy 1.5.26 mostró que
funcionan el aviso, el rechazo de una regla de bloqueo, la retención y la consulta, y esa sesión se reproduce en las pruebas; los
mismos turnos escritos en un terminal de Orchestra aún no se han ejecutado (ver la
[guía de usuario](docs/USER_GUIDE.md#antigravity-terminals-opt-in-plugin)).

### También nuevo en esta versión

- **Recibos de subagentes.** Cuando un subagente de Claude Code vuelve, el agente padre recibe un recibo calculado por código,
  no por un modelo: últimos comandos de test y de compilación con su código de salida, código editado después de la última
  pasada correcta, escrituras fuera del árbol de trabajo, comandos que fallaron y no se repitieron, operaciones de git, y si
  terminó solo o lo cortaron. Una pasada de tests solo cuenta como correcta si su salida enseña que se ejecutó algún test (los
  resúmenes de los ejecutores de tests habituales se leen aunque una tubería oculte el código de salida); se avisa de la erosión
  de tests y, en el modo Super Intelligence, de las ediciones de riesgo que ninguna Second Opinion revisó.
- **Reglas de guarda.** **Ajustes → Reglas** guarda tus propias reglas `warn` / `block`, que se comprueban antes de que un agente
  use una herramienta (Claude Code, y terminales de Codex y Antigravity con sus hooks activados). Los agentes pueden leer las
  reglas pero no escribirlas: la protección propia de la carpeta de reglas y de `bin` solo rechaza escrituras, así que leer las
  reglas desde una shell ya no se rechaza.
- **Carga de la máquina, con GPU y VRAM.** La barra de estado muestra la VRAM (y, si quieres, el uso de la GPU); los agentes
  pueden llamar a `machine_status` y `wait_for_resources` antes de lanzar algo pesado, para que dos de ellos no llenen la RAM o
  la VRAM a la vez.
- **Archivos y trabajos largos en hosts SSH, para los agentes.** `upload_file` / `download_file` por SFTP con SHA-256, y
  trabajos desacoplados (`job_start`, `job_status`, `job_tail`, `job_stop`) que sobreviven a un corte de conexión, con el mismo
  permiso por host y la misma auditoría que `run_command`.
- **Buscar en sesiones anteriores.** Un índice local de texto completo de tus transcripciones de Claude Code, Codex y
  Antigravity, desde lo alto de **Consumo** y, para los agentes, como `search_history` / `read_history`. Las claves, los tokens y
  los correos se quitan antes de indexar; `ORCHESTRA_HISTORY_INDEX=off` apaga el índice.

La [guía de uso](docs/USER_GUIDE.md) tiene una sección para cada cosa.

## Funciones

**Terminales y diseños**
- Cuadrícula ajustable (1×1, 2×1, 1×2, 2×2, 3×3, 4×4 …, *1 + 2* y *Automática*, que crece con el número de paneles) con divisores
  alineados que se arrastran, varios espacios de trabajo (pestañas) que se reordenan y entre los que se mueven paneles, maximizar,
  búsqueda en el panel y arrastrar y soltar.
- PTY reales (ConPTY). La salida se guarda en un búfer (2 MiB por terminal) y se reproduce al volver la ventana desde la bandeja.
- PowerShell, cmd, Git Bash y las distribuciones de WSL se detectan automáticamente.
- Menús contextuales (barra lateral, cuentas, fondo de la cuadrícula, barra de estado) y paleta de comandos (`Ctrl+Shift+P`),
  que también salta a cualquier panel abierto. Cada host SSH guardado lista sus sesiones abiertas con su estado en la barra lateral.
- **Pegar imágenes** en un terminal (`Ctrl+V` con una imagen en el portapapeles): los paneles locales reciben la ruta de un PNG
  guardado en una carpeta de caché; en los paneles SSH la imagen se sube antes al servidor. **Soltar cualquier archivo** en un
  panel: los paneles locales reciben su ruta; los SSH lo suben a una carpeta privada del servidor (se borra al cerrar el panel) y
  reciben la ruta remota. **Copiar** va por el portapapeles del sistema con aviso visible («Copiado» / error), también desde aplicaciones que usan
  el ratón (mantén `Mayús` para seleccionar) y por OSC 52.

**SSH**
- Lista de hosts con carpetas anidadas y etiquetas; importación desde `~/.ssh/config` (eligiendo los hosts; `Include` y `Host *`
  resueltos como hace ssh) o desde un archivo de hosts (Orchestra, Whip, Agentrium); conexión rápida (`usuario@host:puerto`) como
  host sin guardar con Archivos y reenvío de puertos; sesión `tmux` persistente opcional, host de salto, y color y notas por host.
- **Bóveda**: las contraseñas y frases de paso de las claves se guardan en el **Administrador de credenciales de Windows** (nunca en
  el archivo de estado) y se entregan a `ssh.exe` mediante un ayudante `SSH_ASKPASS`, de modo que no se teclea nada en el terminal.
- **Política de claves de host** para hosts con secreto guardado: *Confirmar hosts nuevos* (por defecto; enseña primero la huella) o
  *Confiar en el primer uso*, global y con ajuste propio por host.
- **Claude en un servidor** (opcional, desactivado por defecto): *Abrir Claude aquí* en un host guardado ejecuta Claude Code en ese
  servidor con una de tus cuentas de Claude, mediante un token de `claude setup-token` guardado en el Administrador de credenciales.
  Orchestra teclea el token en la sesión SSH tras un intercambio (sin eco), nunca en argumentos, ficheros ni en el estado; no se instala
  nada en el servidor. Lee los [riesgos](docs/SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host) antes de activarlo.
  Opcionalmente *mantenido vivo* en una sesión tmux del servidor, para que sobreviva a una conexión caída o a cerrar Orchestra; un
  panel mantenido vivo se puede soltar y volver a enganchar, y uno normal pasarse a tmux después (*Mantener vivo*). Una
  cuenta también puede ser **solo un token** (sin carpeta ni sesión en este equipo), usada solo para esto. Cada host puede tener su
  propia cuenta o **etiqueta de cuentas**, y un clic en el host abre Claude allí con ella (Mayús+clic: el shell).
- Gestor de claves SSH: lista las claves de `~/.ssh`, genera una clave ed25519, copia la clave pública e instálala en un servidor.
- **Reconexión automática** con espera creciente cuando se cae una sesión ya establecida (barra con cuenta atrás, *Reconectar
  ya*, *Cancelar*) e **insignia de latencia** en la cabecera de cada panel SSH (verde / ámbar / rojo; el tooltip da última,
  mínima, media, máxima y pérdidas). Ambas vienen activadas y todas las cifras se pueden ajustar. Un panel SSH caído se cubre con
  su estado (reconectando, intento N, o se rindió y por qué) y, al volver, un separador marca cuánto estuvo caído.
- La **bandera del país** junto a cada host SSH de la barra lateral; al pasar el ratón, el país, la red (`AS13335 · Cloudflare,
  Inc.`) y la dirección. El nombre del host se resuelve con el resolvedor del sistema (tu servidor DNS lo ve, igual que cuando
  `ssh` se conecta) y la dirección se busca en una base de datos que viene con la aplicación: ninguna dirección va a ningún servicio
  de geolocalización. Las direcciones privadas y de Tailscale llevan una marca de red; los hosts detrás de un salto y los nombres
  locales (`.local`, `.lan`, de una sola parte) no se buscan. Activada por defecto (Ajustes → Claves SSH).
- Cajón de **Archivos** (SFTP) por panel SSH: navegar, filtrar, subir (botón o soltando), descargar, crear carpetas, renombrar y
  borrar, con progreso y cancelación, y **editar** ficheros de texto de hasta 2 MB sin descargarlos (se guardan de forma atómica si
  el servidor lo permite, y pregunta antes de sobrescribir un cambio hecho en el servidor mientras tanto). Habla SFTP por el mismo `ssh.exe`, así que claves, bóveda y hosts
  de salto funcionan igual.
- **Reenvío de puertos**: cuando un programa de un panel SSH empieza a escuchar (por ejemplo un servidor de desarrollo en
  `localhost:3000`), un aviso ofrece reenviarlo; la insignia de puertos del panel lista los túneles (abrir en el navegador, copiar
  la URL, guardarlo para cada conexión, parar). Los túneles se reconectan solos y conservan el mismo puerto local.
- **Métricas del servidor** opcionales en la barra de estado (CPU, RAM, disco, red y tiempo en marcha del *servidor*), leídas por una
  segunda conexión SSH pequeña; por host, desactivadas por defecto, solo servidores Linux.
- **Estado de Claude desde hosts SSH**, opcional: un Claude Code que corre en un panel SSH sale en *Agentes activos* (trabajando,
  pide permiso, en espera) sin instalar nada; por host, desactivado por defecto. Si quieres, una entrada `statusLine` confirmada en
  el servidor añade modelo, contexto, coste, la tarjeta del agente y el uso de 5 h / 7 d de la cuenta.

**Agentes de IA (Claude, Codex, opencode, Antigravity)**
- Cuentas para los cuatro agentes. Claude: un `CLAUDE_CONFIG_DIR` por suscripción (historial, agentes, skills y plugins se comparten
  con enlaces de carpeta). Codex: un `CODEX_HOME` cada una (dos funcionan a la vez). opencode: una carpeta de datos cada una. Las
  cuentas de la barra lateral se pueden **filtrar, agrupar por proveedor y ordenar**.
- Cuentas de **Antigravity CLI (`agy`)**: una carpeta `~\.antigravity-<nombre>` cada una (la sesión es un fichero
  dentro), o tu sesión de siempre en `~/.gemini`; barras de cuota por grupo de modelos (5 h y semanal) con `agy usage`. Límites: las
  órdenes que lance el agente también ven la carpeta de la cuenta como su `USERPROFILE`, y
  `%APPDATA%\antigravity\credential-user-scope` lo comparten todas las cuentas. Los paneles de Antigravity muestran su cuenta, su
  modelo y el tamaño del contexto, y vuelven a abrir su conversación tras reiniciar (retomarla es *experimental*: sin verificar
  en vivo).
- **GitHub Copilot CLI y Qwen Code** como agentes *experimentales* (hechos a partir de su documentación, sin verificar en vivo):
  una cuenta y paneles cuando su programa está en el `PATH`, nada más. Cada agente es una entrada de `src/lib/agentkinds.json`;
  cómo añadir uno se explica en la [guía de usuario](docs/USER_GUIDE.md#adding-an-agent).
- Elige o cambia la cuenta por terminal; al cambiar, se relanza la conversación del panel con la otra cuenta (también un Claude en
  un host SSH y, si quieres, una sola cuenta para todos los paneles de Claude de un host). Las cuentas del mismo plan se pueden
  enlazar como una suscripción: comparten uso y marcas de límite.
- **Cambio de cuenta al llegar al límite** (opcional): cuando un terminal de Claude muestra su aviso de límite, su conversación
  sigue en la siguiente cuenta libre, dentro de la etiqueta del panel si se abrió con una (desactivado por defecto). Las marcas de
  límite sobreviven a un reinicio y los menús de cuentas las muestran. Claude en hosts SSH tiene su propia opción para esto.
- Las conversaciones de Claude **se retoman tras reiniciar** (`claude --resume <id>`).
- Los paneles de Claude **hibernan** (el botón de la luna, o solos tras un rato inactivos; desactivado de serie) y retoman la
  misma conversación con un clic. Un **selector de conversaciones** abre cualquier conversación guardada de la carpeta del panel
  (en él o en uno nuevo), y los paneles toman el nombre de su carpeta, el que Claude da a la conversación o el tuyo (doble clic en
  el título).
- **Opciones de arranque de Claude**: no preguntar la confianza de la carpeta, arrancar saltando permisos y limitar los
  subagentes (todo opcional).
- **Addon Second Opinion** (Ajustes → Addons, apagado por defecto): tus agentes piden opinión a modelos de otra familia (Gemini
  con Antigravity, GPT con Codex, Claude, OpenRouter o un servidor local) con la conversación, archivos, una carpeta del proyecto
  en solo lectura e imágenes como contexto. Eliges en qué cuentas de agente está, qué cuentas usa (cambia de cuenta si una se
  queda sin cuota) y qué modelos ofrece. Las consultas son conversaciones: seguimientos, debates del panel e hilos (ver
  [Super Intelligence](#super-intelligence-tu-agente-lo-discute-con-otros-modelos)). Necesita Node.js. La tarjeta explica qué se envía y a dónde.
- **Barras de uso** (ventanas de 5 horas y 7 días, tiempo hasta el reinicio) tomadas de la línea de estado de Claude Code, y una
  consulta a Anthropic **opcional** que funciona incluso sin ningún terminal abierto.
- **Árbol de agentes activos** con estado, tareas, subagentes y tokens por sesión (hilo principal y subagentes por separado); clic
  para enfocar el terminal. **`Ctrl+Shift+A`** salta al siguiente agente que te espera (también en otras pestañas) y la lista
  *Necesitan atención* los enseña todos; aviso de Windows opcional cuando Orchestra no está delante (un clic en él lleva a ese panel), y la barra de tareas sigue
  parpadeando mientras uno espera. Un panel que **terminó sin que lo vieras** mantiene un marco verde (y su pestaña un punto verde)
  hasta que lo enfocas; no suena nada para el panel que estás mirando. **Visor de subagentes**: un cajón de solo lectura que sigue en directo la transcripción de un subagente,
  con el **recibo** del subagente arriba (lo que de verdad ejecutó y cambió, contado por código).
- **Reglas de guarda** (Ajustes → Reglas): tus propias reglas `warn` / `block`, que se comprueban antes de que un agente use una herramienta
  (Claude Code; terminales de Codex y Antigravity con sus hooks activados). Los agentes pueden listarlas pero no cambiarlas.
- **Hooks en terminales de Codex** (Ajustes → Addons; apagado por defecto, *experimental: sin verificar en vivo*): el modo y
  las reglas de guarda para Codex, mediante los hooks del propio Codex en la línea de comandos de arranque. Sin recibos para los subagentes de Codex.
- **Hooks de Orchestra para Antigravity** (Ajustes → Addons; se instala por cuenta, *experimental: sin verificar en vivo*): el modo y
  las reglas de guarda para los terminales de Antigravity, mediante un plugin para la CLI agy que Orchestra instala y quita solo
  cuando pulsas el botón. Sin recibos para los subagentes de Antigravity.
- **Carga de la máquina para los agentes**: las herramientas MCP `machine_status` y `wait_for_resources` (CPU, RAM, GPU y VRAM, procesos que más gastan).
- Política de selección de cuenta (manual, por turnos, reinicio más cercano, más cuota libre), **etiquetas de cuentas** (grupos de
  cuentas de Claude con su propia cola y política, también *por orden*) y **autocompactado** opcional mientras
  estás ausente (escribe `/compact` en un Claude inactivo poco antes de que caduque su caché del prompt; experimental).
- Un **servidor MCP** local permite que los agentes vean los hosts y terminales que permitas expresamente (permiso por host,
  registro de auditoría). El acceso por host es `read` (los agentes leen terminales), `ask` (también pueden ejecutar un comando con `run_command`, pero solo tras aprobar tú ese comando exacto en un diálogo) o `full` (ejecutan comandos sin preguntar). En `ask`/`full` los agentes también pueden subir y bajar archivos (SFTP, con SHA-256) y lanzar comandos largos como trabajos en segundo plano que pueden seguir y detener. Cada intento queda auditado.
- **Vista MCP** (barra superior → **MCP**): todos los servidores MCP de todas las cuentas en una tabla (ámbitos usuario y local de
  Claude, Codex, opencode). Pruébalos (herramientas encontradas, o por qué no), instala uno en varias cuentas a la vez desde un
  formulario o pegando el comando de un README, compara lado a lado cuando el mismo servidor tiene dos versiones e iguala las demás
  a una, quítalo, y apruébalo, enciéndelo o inicia sesión donde la cuenta lo pida. Cada cambio enseña antes la edición exacta y se
  puede deshacer. Cada servidor muestra cuántos tokens, aproximadamente, añaden sus herramientas a cada sesión.
- **Vista Consumo** (barra superior → **Consumo**): adónde van los tokens de Claude Code, leído de las transcripciones locales (no
  se envía nada). Por periodo (hoy, 7 o 30 días), sesión, proyecto, modelo y subagente, en equivalentes de token de entrada o en
  USD estimados a precios de la API; un cajón por panel muestra la sesión actual. Las tarjetas de **consejos** señalan los mayores
  derroches (ficheros leídos enteros una y otra vez, cachés que caducan en las pausas, una base fija pesada…) con el ahorro como
  «antes → después» y la suposición que hay detrás. **Buscar en sesiones anteriores** (texto completo, índice local; los agentes tienen `search_history`). **Copiar informe para tu IA** da un resumen en Markdown para pegar en un chat, y
  el servidor MCP ofrece el mismo informe como herramienta `usage_report`.

**Barra de estado**
- Una barra fina abajo: nombre del equipo, CPU, RAM, VRAM y uso de la GPU, lectura/escritura de disco, red de bajada/subida, tiempo encendido, agentes
  trabajando / esperando y la ventana de uso de Claude más alta. Elige, reordena y ajusta el ritmo de los elementos; clic derecho
  para un menú rápido.
- **Por pestaña**: cada pestaña puede tener sus propios elementos, y los elementos de contexto (panel enfocado, destino SSH, rama de
  git, latencia SSH, cuenta y estado del agente) siguen al panel enfocado.

**Etiqueta de rama de git**
- Una etiqueta en la cabecera de cada panel local: rama, archivos modificados, commits por delante / por detrás; punto ámbar =
  cambios, rojo = conflictos o un rebase / merge en curso. Solo lectura (solo `git status` / `rev-parse`). Los paneles SSH todavía no
  muestran nada.

**Personalización**
- 21 temas de color integrados, más importación de temas de Windows Terminal, iTerm2, Alacritty y Orchestra; exporta y renombra los
  tuyos.
- Fuentes (con comprobación de «instalada en este PC»), cursor, historial, color de acento, notificaciones, intervalos de escaneo.
- **Copia de seguridad / restauración**: *Exportar todo* a un único archivo JSON (ajustes, hosts SSH, cuentas, temas, espacios de
  trabajo; sin contraseñas ni sesiones) e *Importar todo* (combinar o reemplazar, sección por sección). **Copia cifrada** opcional
  que además lleva tus contraseñas SSH y frases de paso de claves guardadas (Argon2id + XChaCha20-Poly1305, con tu passphrase;
  nunca los inicios de sesión de los agentes).
- Interfaz en **inglés y español** (sigue a Windows por defecto).

## Capturas

| | |
|---|---|
| ![Barra lateral con las cuentas agrupadas por proveedor](docs/screenshots/sidebar-accounts.png)<br>Cuentas agrupadas por proveedor, con barras de uso | ![Cajón del visor de subagentes](docs/screenshots/subagent-drawer.png)<br>Visor de subagentes: transcripción en directo, solo lectura |
| ![Barra de estado de una pestaña SSH](docs/screenshots/statusbar-ssh.png)<br>Barra de estado de una pestaña SSH con las métricas del servidor | ![Ajustes del terminal](docs/screenshots/settings-terminal.png)<br>Ajustes → Terminal |
| ![Copia de seguridad en Ajustes → Datos](docs/screenshots/settings-data-backup.png)<br>Ajustes → Datos: copia de seguridad completa | ![Ajustes → Agentes, autocompactado](docs/screenshots/settings-autocompact.png)<br>Ajustes → Agentes: autocompactado en ausencia, y por qué no actúa ahora |
| ![Vista MCP con los servidores probados](docs/screenshots/mcp-view.png)<br>Vista MCP: todos los servidores de todas las cuentas, probados, con dos versiones de uno | ![Instalar un servidor MCP en varias cuentas](docs/screenshots/mcp-install-preview.png)<br>Instalar un servidor en tres cuentas: el cambio exacto, antes de aplicarlo |
| ![Vista Consumo, últimos 7 días](docs/screenshots/consumption-view.png)<br>Consumo de los últimos 7 días: adónde van los tokens y consejos con el ahorro | ![Cajón de consumo de la sesión junto al terminal](docs/screenshots/consumption-session.png)<br>Consumo de una sesión, junto a su terminal |

Las capturas están en inglés (la interfaz base).

## Instalación

Descarga los archivos desde la página de [Releases](../../releases). Hay dos opciones:

| Archivo | Qué es |
|---|---|
| `Orchestra_0.6.2_x64-setup.exe` | Instalador NSIS, **por usuario** (sin permisos de administrador), en inglés / español. |
| `Orchestra_0.6.2_x64-portable.exe` | Ejecutable portátil (unos 23 MB). Ponlo donde quieras y ejecútalo. |

Notas:

- **Windows 10 u 11 (64 bits)** con el **runtime de Microsoft Edge WebView2**. Viene con Windows 11 y con Windows 10 actualizado; si
  falta, instálalo desde Microsoft («Evergreen Runtime»).
- **Los binarios no están firmados**, así que SmartScreen de Windows puede avisar («Windows protegió su PC»). Si has descargado el
  archivo desde la página de Releases de este repositorio, elige *Más información → Ejecutar de todas formas*.
- **Actualizaciones:** la versión instalada mira la página de Releases al arrancar y cada 6 horas (Ajustes → General, se puede
  apagar) y avisa cuando hay una versión nueva. *Actualizar* descarga el instalador, comprueba su firma, lo instala y reinicia
  Orchestra; tus paneles y sesiones de Claude se restauran. El exe portátil solo ofrece abrir la página de descarga.
- Para SSH necesitas el cliente OpenSSH (`ssh.exe`, una característica opcional de Windows que suele venir ya instalada). Para la
  etiqueta de git necesitas `git` en el `PATH`. Para los agentes necesitas la CLI del propio agente (`claude`, `codex`, `opencode`,
  `agy`) en el `PATH`; Second Opinion necesita además Node.js.
- **Dónde están tus datos:** `%APPDATA%\dev.orchestra.app\` (`state.json`, `quota\`, `mcp\`, `bin\`). Los secretos viven en el
  Administrador de credenciales de Windows, con el nombre de servicio `dev.orchestra.app`. Abrir Orchestra otra vez trae al frente
  el que ya está abierto. `ORCHESTRA_INSTANCE=<nombre>` o `ORCHESTRA_DATA_DIR=<carpeta nueva vacía>` arranca una **instancia aparte**
  con sus propios datos, secretos guardados (`dev.orchestra.app-<nombre>`) y perfil de ventana, marcada con una etiqueta, que funciona
  junto a la normal; una carpeta de datos que ya usó una versión anterior sigue siendo una copia portátil de la normal, con sus
  secretos guardados ([detalles](docs/USER_GUIDE.md#troubleshooting)).

## Primeros pasos

1. Abre Orchestra. Pulsa `Ctrl+Shift+T` (o haz clic en una casilla **Nuevo terminal** de la cuadrícula) para abrir tu primer shell.
2. **Añade una cuenta** si usas un agente de IA: el `+` junto a **CUENTAS** en la barra lateral → elige Claude, Codex, opencode o
   Antigravity → créala y luego inicia sesión en el terminal que se abre (`/login` en Claude, el botón *Iniciar sesión* en los
   demás).
3. **Añade un host SSH**: el `+` junto a **SSH**, o escribe `usuario@host:puerto` en el cuadro *Conectar* y pulsa Enter. Elige
   *Contraseña (guardada de forma segura)* en el diálogo del host si quieres usar la bóveda.
4. Cambia el **diseño** con el botón de la cuadrícula arriba a la derecha (por ejemplo 2 × 2) y arrastra hosts, cuentas o paneles a
   las casillas.
5. Abre los **Ajustes** (`Ctrl+,`) para elegir tema y fuente, y afinar la barra de estado, la reconexión automática y más. Pulsa
   `Ctrl+Shift+P` en cualquier momento para la paleta de comandos.

Hay recetas paso a paso (en inglés) en la [Guía de usuario](docs/USER_GUIDE.md).

## Atajos de teclado

Funcionan aunque un terminal tenga el foco. Todavía no se pueden reasignar. La misma lista está en Ajustes → Atajos.

| Atajo | Acción |
|---|---|
| `Ctrl+,` | Abrir los ajustes (alternar) |
| `Ctrl+Shift+P` | Paleta de comandos |
| `Ctrl+Shift+B` | Mostrar / ocultar la barra lateral |
| `Esc` | Cerrar el diálogo abierto |
| `Ctrl+Shift+N` | Nueva sesión (dónde, qué, carpeta, cuenta…) |
| `Ctrl+Shift+T` | Terminal nuevo (primer shell) |
| `Ctrl+Shift+W` | Cerrar el panel enfocado |
| `Ctrl+Shift+Enter` | Maximizar / restaurar el panel enfocado |
| `Ctrl+Shift+F` | Buscar en el panel enfocado |
| `Alt+←` `Alt+→` `Alt+↑` `Alt+↓` | Mover el foco entre paneles |
| `Alt+Shift+←` `→` `↑` `↓` | Intercambiar el panel con foco con su vecino |
| `Alt+1` … `Alt+9` | Ir al panel número N |
| `Ctrl+PageUp` / `Ctrl+PageDown` | Espacio de trabajo anterior / siguiente |
| `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` | Mover el espacio de trabajo a la izquierda / derecha |
| `Ctrl+Alt+1` … `Ctrl+Alt+9` | Ir al espacio de trabajo número N |
| `Ctrl++` / `Ctrl+-` | Fuente del terminal más grande / más pequeña |
| `Ctrl+0` | Restablecer el tamaño de fuente del terminal |
| `Ctrl+C` | Copiar si hay selección (si no, se envía al programa) |
| `Ctrl+Shift+C` / `Ctrl+V` | Copiar la selección / pegar |

## Configuración

Todo está en **Ajustes** (`Ctrl+,`) y se aplica al instante. Pestañas: **General** (cierre de ventana, color de acento, idioma, barra
de estado), **Terminal** (fuente, cursor, historial, temas, etiqueta de git), **Agentes** (política de cuentas, cambio al llegar al límite, intervalo de
escaneo, notificaciones, retomar, captura de uso, consulta de uso, autocompactado), **Cuentas**, **MCP de tus cuentas**, **Claves
SSH** (política de claves de host, reconexión automática, insignia de latencia, gestor de claves), **Servidor MCP propio** (acceso
por host, registro de auditoría), **Addons** (Second Opinion, valores por defecto de Super Intelligence, hooks de Codex y
Antigravity), **Reglas** (reglas de guarda), **Atajos** (solo lectura) y **Datos** (archivo de estado, importar / exportar
ajustes, copia de seguridad completa, restablecer).

Haz copia con **Ajustes → Datos → Copia de seguridad completa → Exportar todo**. En la [Guía de usuario](docs/USER_GUIDE.md#backup-and-restore)
se explica qué entra y qué no.

## Seguridad y privacidad

Orchestra se ejecuta con los permisos de tu usuario. Habla con `127.0.0.1`, con los hosts SSH que configures, con la página de
Releases de GitHub para buscar actualizaciones (Ajustes → General, se puede apagar) y, solo si los activas, con los servicios de
abajo. Las CLI de agentes que arranca (por ejemplo `agy usage` para las barras de cuota de Antigravity, o un servidor MCP que
pruebes) hablan con sus propios servicios.

- **Sin telemetría.** La **consulta de uso** está **desactivada por defecto**, pide confirmación expresa y hace una petición de
  solo lectura a `api.anthropic.com` por cada cuenta de Claude con sesión iniciada.
- **Second Opinion** (apagado por defecto) manda la consulta (pregunta, archivos y, según el modo, la transcripción de la sesión o
  el cambio) a los asesores que hayas activado: a través de sus propias CLI, o a OpenRouter, OpenAI o un servidor local. Antes
  pasa el filtro de privacidad descrito en [Super Intelligence](#super-intelligence-tu-agente-lo-discute-con-otros-modelos).
- **Las banderas de los hosts SSH**: el nombre del host se resuelve con el resolvedor del sistema, así que llega a tu servidor DNS
  igual que cuando `ssh` se conecta; luego la dirección se busca en local en las bases de datos DB-IP Lite que vienen dentro de
  Orchestra. Ninguna dirección va a ningún servicio de geolocalización. Adónde va cada host se le pregunta al propio `ssh`
  (`ssh -G`, que lee la configuración y nunca se conecta). Los nombres que `~/.ssh/config` manda por un salto y los nombres
  locales que se difundirían por la red local (de una sola parte, `.local`, `.lan`, `.home.arpa`, `.internal`, `.localdomain`) no
  se resuelven; si la configuración de ssh usa `Match exec` o `CanonicalizeHostname`, no se ejecuta `ssh -G` y no se busca nada.
- **El archivo de estado (`state.json`) no contiene secretos**: solo diseño, hosts, cuentas y ajustes.
- **Las contraseñas y frases de paso SSH** van al Administrador de credenciales de Windows; ningún comando las devuelve a la interfaz.
- **Las credenciales de Claude / Codex / opencode / Antigravity nunca se copian ni se modifican.** Por defecto Orchestra no lee los tokens OAuth de
  Claude; solo lo hace la consulta de uso opcional (dos campos de `.credentials.json`, que nunca se guardan ni se registran). La opción
  *Claude en un servidor* usa un token de `claude setup-token` que pegas tú (Administrador de credenciales) y solo lo pone en el entorno
  del proceso `claude` remoto.
- El **servidor MCP** escucha solo en `127.0.0.1`, protegido por un token secreto, y solo expone los hosts y terminales que permitas. Las herramientas que pueden cambiar algo (`run_command`, `upload_file`, `download_file`, `job_start`, `job_stop`) siguen la misma regla: los hosts `read` las rechazan, los `ask` necesitan tu aprobación cada vez y los `full` las ejecutan directamente (mira [docs/SECURITY.md](docs/SECURITY.md)). En este PC esas herramientas de archivos nunca tocan AppData,
  los datos de Orchestra, `.ssh` ni las carpetas de cuenta de ningún agente (`.claude*`, `.codex*`, `.antigravity*`, `.opencode*` y las demás).
- Las copias de seguridad y los hosts exportados **no contienen secretos**, salvo la **copia cifrada** opcional, que lleva las
  contraseñas y frases de paso SSH guardadas cifradas con tu passphrase (nunca los inicios de sesión de los agentes); una copia
  importada se trata como dato no fiable y se valida.

Modelo completo, función por función (en inglés): [docs/SECURITY.md](docs/SECURITY.md). Para informar de una vulnerabilidad, mira
[SECURITY.md](SECURITY.md).

## Compilar desde el código fuente

Requisitos: Windows 10/11, **Node.js 20.19+ o 22.12+** (la CI usa 22), **Rust estable** con la cadena de herramientas MSVC (Visual
Studio Build Tools, «Desarrollo de escritorio con C++») y el runtime de WebView2.

```powershell
npm install
node scripts/geoip-update.mjs                  # bases de datos de IP para las banderas SSH (no están en git; `npm run tauri` las baja)
npm run tauri dev                              # desarrollo con recarga en caliente
npm run build                                  # solo la interfaz web (salida en dist/)
npx tauri build --debug --no-bundle            # ejecutable de depuración, sin instalador
npx tauri build --bundles nsis                 # compilación release + instalador NSIS
```

El ejecutable release queda en `src-tauri\target\release\orchestra.exe` y el instalador en
`src-tauri\target\release\bundle\nsis\`.

### Comprobaciones

```powershell
npm run check                                  # svelte-check (tipos)
npm test                                       # node --test: módulos TypeScript puros
npm run i18n:check                             # diccionarios, claves sin usar, texto fijo en el código
cd src-tauri; cargo test       # pruebas de Rust (ConPTY real, HTTP local, analizadores, seguridad)
```

La interfaz también funciona en un navegador normal (`npm run dev`, abre http://127.0.0.1:1420/) en **modo demo** con datos falsos,
que es como se hicieron las capturas.

Para probar una compilación real sin tocar tus datos, arráncala con `ORCHESTRA_INSTANCE=qa` (o con `ORCHESTRA_DATA_DIR` apuntando a
una carpeta vacía): una instancia aparte con sus propios datos, servicio de la bóveda y perfil de WebView2, junto a tu Orchestra
normal. El servidor MCP prefiere un puerto fijo (47821), así que la segunda instancia usa otro. Los detalles para contribuir están en [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) (en inglés).

## Estructura del proyecto

```
src/                  App Svelte 5 (components/) y lógica TypeScript pura (lib/, probada con node --test)
src/lib/locales/      Diccionarios de la interfaz: en/ (base) y es/
src-tauri/src/        Backend en Rust: PTY, ayudantes SSH, bóveda, agentes, cuotas, servidor MCP, git, métricas, hooks
src-tauri/tests/      Pruebas de integración de Rust (ayudante askpass)
addons/               Addon Second Opinion (servidor MCP en Node.js), empaquetado en src-tauri/addons/
scripts/              Herramientas de publicación, i18n y empaquetado del addon, pruebas de extremo a extremo, y sus tests
docs/                 Arquitectura, seguridad, i18n, guía de usuario, contribución, capturas, notas internas
.github/              Flujo de CI, plantillas de issues y de pull requests
```

Índice de la documentación: [docs/README.md](docs/README.md).

## Estado y limitaciones conocidas

Orchestra 0.6.2 (la 0.1.0 fue la primera versión pública) es un proyecto de una sola persona, que su autor usa a diario en Windows 11 con sesiones reales de Claude Code y
servidores SSH reales. Se instala y se actualiza con su propio instalador y actualizador, y la CI (comprobación de tipos, tests y
pruebas de Rust) se ejecuta en cada subida. Qué cambió en cada versión, y cómo se probó, está en el [changelog](CHANGELOG.md).

- **Pruebas automáticas**: modelo de la cuadrícula, ajustes, políticas de cuentas, formato del uso, auto-compact, temas, copia de
  seguridad e i18n (TypeScript); PTY, lector de `~/.ssh/config`, cuenta de tokens, protocolo MCP y sus comprobaciones de seguridad,
  askpass, claves de host, SFTP, reenvío de puertos y consulta de uso (Rust); recibos, reglas de guarda, los hooks y la barrera
  de escritura de Super Intelligence (Rust) y el addon Second Opinion (`node --test scripts/*.test.mjs`). Las pruebas de
  seguridad se comprobaron plantando fallos.
- **Pendiente de confirmar**: el arreglo del ratón en Windows 10 de la 0.4.8 ([#1](https://github.com/Jonirulah/Orchestra/issues/1))
  se comprobó en Windows 11 forzando el anfitrión de consola incluido, no en un equipo con Windows 10. El autor no usa Windows 10:
  se agradecen los informes desde ahí.
- **Experimental, sin verificar en vivo**: los hooks de los terminales de Codex y Antigravity (modo Super Intelligence y reglas
  de guarda), retomar los paneles de Antigravity, el lector de sesiones anteriores de Codex, Second Opinion con un Codex real y
  los agentes Copilot CLI y Qwen Code. Están hechos a partir de documentación, código fuente o una sesión grabada; se agradecen
  los informes.
- **Límites del modo Super Intelligence**: la barrera de escritura alrededor de las carpetas de Orchestra frena la escritura
  obvia, no todos los rodeos (no es un sandbox); la comprobación del árbol de trabajo necesita un repositorio git y no sabe quién
  cambió un archivo. Detalles en la [guía de usuario](docs/USER_GUIDE.md#super-intelligence-mode).
- **Solo Windows.** No hay versión para macOS ni Linux. Los binarios no están firmados, así que SmartScreen puede avisar al abrirlos.
- **No incluido**: escribir en terminales por MCP (el servidor MCP lista hosts y terminales, lee terminales, ejecuta órdenes,
  mueve archivos y lanza trabajos), fragmentos y difusión, barras de uso de Codex / opencode. Los paneles SSH no muestran la rama de git; las
  métricas remotas son solo para Linux; las sesiones de Codex / opencode solo se detectan por el nombre del proceso (sin tokens ni datos de sesión); no hay recibos de subagentes para
  Codex ni Antigravity.

## Contribuir

Se agradecen issues y pull requests. Lee antes [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md); los cambios visibles para el usuario
van en [CHANGELOG.md](CHANGELOG.md).

## Licencia

[MIT](LICENSE). Creado por [@jonirulah](https://github.com/Jonirulah).

Orchestra incluye el anfitrión de consola de Windows (`conpty.dll` y `OpenConsole.exe`) de
[Windows Terminal](https://github.com/microsoft/terminal), de Microsoft, con licencia MIT
([aviso](src-tauri/vendor/conpty/LICENSE)). Se usa en Windows 10, donde el del sistema no pasa los clics del ratón a las
apps de terminal; con `ORCHESTRA_CONPTY=bundled` u `ORCHESTRA_CONPTY=system` se fuerza uno u otro. El código portado de
otros proyectos está, con sus avisos, en [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
