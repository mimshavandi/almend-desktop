# The first-run tour in Spanish (Español, tuteo, neutral for Spain and Latin America:
# "equipo" for "computer"), translated from en.ftl.

# What the controls the tour points at are called on screen. The rest of the app is not
# translated yet, so these are the app's own labels in every language.
control-download-model = Download model
control-open = Open
control-use-for-chat = Use for new chats
control-set-as-default = Set as default
control-chat = New chats
control-settings-path = Settings › About › Help and legal
control-skill-summarize = Summarize
control-skill-write-email = Write email

step-get-model =
    .label = Obtén un modelo
    .title = Descarga un modelo para este equipo
    .text = Selecciona { control-download-model } en el modelo recomendado. Se ejecuta en este dispositivo: nada de lo que escribas lo abandona. La descarga contacta con Hugging Face; tus chats nunca se envían allí. O añade una clave de proveedor en su lugar.
    .waiting = Esperando a que selecciones { control-download-model }.
    .where = Mostrar modelos

step-choose-model =
    .label = Elígelo para el chat
    .title = Elígelo para el chat
    .text = Tu modelo está listo. Almend nunca elige uno por ti, así que ponlo como predeterminado para { control-chat } para que responda a los chats.
    .waiting = Esperando a que lo elijas.
    .where = Mostrar modelos

step-first-message =
    .label = Envía tu primer mensaje
    .title = Envía tu primer mensaje
    .text = Escribe algo, o prueba con “Crea una página web sencilla de lista de tareas donde pueda añadir elementos y marcarlos como hechos.” Pulsa Intro para enviar. Va al modelo que elegiste. Almend nunca envía nada por ti.
    .waiting = Esperando a que lo envíes.
    .where = Mostrar el cuadro de mensaje

step-open-artifact =
    .label = Abre el artefacto
    .title = Abre el artefacto
    .text = Esa tarjeta es un artefacto: algo que conservas, como una página, un diagrama o un documento. Selecciona { control-open } para verlo junto al chat. Se ejecuta en un marco aislado, y cada cambio que pides es una versión a la que puedes volver.
    .waiting = Esperando a que lo abras.
    .where = Mostrar el chat

step-projects =
    .label = Chats y proyectos
    .title = Chats y proyectos
    .text = Un proyecto reúne chats relacionados, con instrucciones y archivos que se aplican a todos ellos. Cada chat se guarda en este equipo.
    .where = Mostrar proyectos

step-tools =
    .label = Herramientas y aprobaciones
    .title = Herramientas y aprobaciones
    .text = Las herramientas permiten a un modelo hacer más que escribir, como leer un archivo. Almend pregunta antes de que una herramienta actúe, y puedes permitirla una vez o denegarla. Añade servidores de herramientas aquí.
    .where = Mostrar herramientas

step-approval =
    .label = Mira una aprobación
    .title = Eso fue una aprobación
    .text = Almend preguntó antes de que la herramienta actuara, y tu decisión queda registrada en esta tarjeta.
    .where = Mostrar el chat

step-memory =
    .label = Memoria
    .title = Memoria
    .text = Almend puede recordar lo que te importa, en una lista corta que puedes leer y cambiar. Nunca guarda datos de salud, asuntos de dinero, números de documentos de identidad ni contraseñas.
    .where = Mostrar la memoria

step-skills =
    .label = Habilidades
    .title = Habilidades
    .text = Una habilidad cambia cómo trabaja Almend en un chat, como { control-skill-summarize } o { control-skill-write-email }. Adminístralas aquí y luego elige una en el cuadro de mensaje.
    .where = Mostrar habilidades

step-dictate =
    .label = Dicta
    .title = Dicta con tu voz
    .text = Selecciona el micrófono, o usa su atajo, y habla. Tus palabras van al cuadro de mensaje y no se envía nada: las lees, las cambias y pulsas Intro. La voz se convierte en texto en este equipo. La primera vez, Almend te pide que descargues un modelo de voz.
    .where = Mostrar el cuadro de mensaje

step-node =
    .label = Tu Node
    .title = Tu Node
    .text = Un Node es Almend ejecutándose en una máquina tuya. Mantiene tus chats sincronizados entre tus dispositivos y ejecuta tareas mientras la aplicación está cerrada. Forma parte de { $plan }, con una prueba de 14 días. Almend funciona por completo sin él.
    .where = Mostrar los ajustes de dispositivos

choose-model-button = Tu modelo está listo. Almend nunca elige uno por ti, así que selecciona <strong>{ control-use-for-chat }</strong> para que responda a los chats.
choose-model-menu = Tu modelo está listo. Almend nunca elige uno por ti, así que abre <strong>{ control-set-as-default }</strong> y elige <strong>{ control-chat }</strong> para que responda a los chats.

start-title = Te damos la bienvenida a Almend
start-body = Almend es un espacio de trabajo de IA que se ejecuta en tu equipo. Tus chats, proyectos y archivos se quedan aquí: no hay cuenta de Almend ni servidor de Almend, y Almend no recopila datos de uso.
start-tour = Haz un recorrido corto por la aplicación real. Yo señalo un control, tú lo pruebas, y el recorrido sigue cuando lo haces. Lleva unos minutos, una descarga puede seguir en segundo plano y puedes parar cuando quieras.
start-help = Almend te permite chatear con los modelos de IA que elijas: uno que se ejecuta en este equipo, o un proveedor para el que añades una clave. Sus respuestas pueden ser erróneas o inventadas, así que comprueba todo lo importante. Almend recuerda hasta dónde llegaste en el recorrido, solo en este equipo.
start-take = Hacer el recorrido
start-not-now = Ahora no

card-heading = Primeros pasos
card-show-checklist = Mostrar la lista
card-collapse-checklist = Contraer la lista
card-hide = Ocultar Primeros pasos
card-progress = { $done } de { $of } esenciales hechos
card-all-done = Lo esencial está hecho.
card-essentials = Esenciales
card-explore = Explorar
card-start-tour = Empezar el recorrido
card-done = Hecho
card-next = Lo siguiente
card-later = Más tarde: { $reason }
card-downloading = Descargando
card-downloading-percent = Descargando · { $percent } %
card-reason-needs-model = necesita un modelo
card-reason-needs-artifact = necesita un artefacto
card-reason-when-tool-asks = cuando una herramienta pregunta

coach-step = Paso { $n } de { $of }
coach-back = Atrás
coach-next = Siguiente
coach-skip-for-now = Omitir por ahora
coach-skip-tour = Omitir recorrido

toast-cant-read = No se pudo leer en qué punto está el recorrido.
toast-cant-save = No se pudo guardar en qué punto está el recorrido.
toast-stopped = Recorrido detenido. Repítelo en { control-settings-path }. Tu lista está en la barra lateral.
toast-hidden = Primeros pasos está oculto. Está en { control-settings-path } si quieres recuperarlo.
toast-undo = Deshacer

settings-take = Hacer el recorrido
settings-replay = Repetir el recorrido
settings-about = Un paseo corto por la aplicación real: obtener un modelo, enviar un mensaje, abrir un artefacto. No cambia nada por ti. Almend recuerda hasta dónde llegaste, solo en este equipo.
