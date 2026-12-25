import { PLAN_NAME } from "../../plan";
import { en } from "./en";
import type { TourText } from "./types";

// Español, tuteo, neutral for Spain and Latin America ("equipo" for "computer"). Translated from the
// approved English in `en.ts`; for the native-speaker review.
export const es: TourText = {
  // The app's own labels: nothing outside the tour is translated yet.
  controls: en.controls,
  steps: {
    "get-model": {
      label: "Obtén un modelo",
      title: "Descarga un modelo para este equipo",
      text: "Selecciona {downloadModel} en el modelo recomendado. Se ejecuta en este dispositivo: nada de lo que escribas lo abandona. La descarga contacta con Hugging Face; tus chats nunca se envían allí. O añade una clave de proveedor en su lugar.",
      waiting: "Esperando a que selecciones {downloadModel}.",
      where: "Mostrar modelos",
    },
    "choose-model": {
      label: "Elígelo para el chat",
      title: "Elígelo para el chat",
      text: "Tu modelo está listo. Almend nunca elige uno por ti, así que ponlo como predeterminado para {chat} para que responda a los chats.",
      waiting: "Esperando a que lo elijas.",
      where: "Mostrar modelos",
    },
    "first-message": {
      label: "Envía tu primer mensaje",
      title: "Envía tu primer mensaje",
      text: "Escribe algo, o prueba con “Crea una página web sencilla de lista de tareas donde pueda añadir elementos y marcarlos como hechos.” Pulsa Intro para enviar. Va al modelo que elegiste. Almend nunca envía nada por ti.",
      waiting: "Esperando a que lo envíes.",
      where: "Mostrar el cuadro de mensaje",
    },
    "open-artifact": {
      label: "Abre el artefacto",
      title: "Abre el artefacto",
      text: "Esa tarjeta es un artefacto: algo que conservas, como una página, un diagrama o un documento. Selecciona {open} para verlo junto al chat. Se ejecuta en un marco aislado, y cada cambio que pides es una versión a la que puedes volver.",
      waiting: "Esperando a que lo abras.",
      where: "Mostrar el chat",
    },
    projects: {
      label: "Chats y proyectos",
      title: "Chats y proyectos",
      text: "Un proyecto reúne chats relacionados, con instrucciones y archivos que se aplican a todos ellos. Cada chat se guarda en este equipo.",
      where: "Mostrar proyectos",
    },
    tools: {
      label: "Herramientas y aprobaciones",
      title: "Herramientas y aprobaciones",
      text: "Las herramientas permiten a un modelo hacer más que escribir, como leer un archivo. Almend pregunta antes de que una herramienta actúe, y puedes permitirla una vez o denegarla. Añade servidores de herramientas aquí.",
      where: "Mostrar herramientas",
    },
    approval: {
      label: "Mira una aprobación",
      title: "Eso fue una aprobación",
      text: "Almend preguntó antes de que la herramienta actuara, y tu decisión queda registrada en esta tarjeta.",
      where: "Mostrar el chat",
    },
    memory: {
      label: "Memoria",
      title: "Memoria",
      text: "Almend puede recordar lo que te importa, en una lista corta que puedes leer y cambiar. Nunca guarda datos de salud, asuntos de dinero, números de documentos de identidad ni contraseñas.",
      where: "Mostrar la memoria",
    },
    skills: {
      label: "Habilidades",
      title: "Habilidades",
      text: "Una habilidad cambia cómo trabaja Almend en un chat, como {skillSummarize} o {skillWriteEmail}. Adminístralas aquí y luego elige una en el cuadro de mensaje.",
      where: "Mostrar habilidades",
    },
    dictate: {
      label: "Dicta",
      title: "Dicta con tu voz",
      text: "Selecciona el micrófono, o usa su atajo, y habla. Tus palabras van al cuadro de mensaje y no se envía nada: las lees, las cambias y pulsas Intro. La voz se convierte en texto en este equipo. La primera vez, Almend te pide que descargues un modelo de voz.",
      where: "Mostrar el cuadro de mensaje",
    },
    node: {
      label: "Tu Node",
      title: "Tu Node",
      text: `Un Node es Almend ejecutándose en una máquina tuya. Mantiene tus chats sincronizados entre tus dispositivos y ejecuta tareas mientras la aplicación está cerrada. Forma parte de ${PLAN_NAME}, con una prueba de 14 días. Almend funciona por completo sin él.`,
      where: "Mostrar los ajustes de dispositivos",
    },
  },
  chooseModel: {
    button: "Tu modelo está listo. Almend nunca elige uno por ti, así que selecciona <strong>{useForChat}</strong> para que responda a los chats.",
    menu: "Tu modelo está listo. Almend nunca elige uno por ti, así que abre <strong>{setAsDefault}</strong> y elige <strong>{chat}</strong> para que responda a los chats.",
  },
  start: {
    title: "Te damos la bienvenida a Almend",
    body: "Almend es un espacio de trabajo de IA que se ejecuta en tu equipo. Tus chats, proyectos y archivos se quedan aquí: no hay cuenta de Almend ni servidor de Almend, y Almend no recopila datos de uso.",
    tour: "Haz un recorrido corto por la aplicación real. Yo señalo un control, tú lo pruebas, y el recorrido sigue cuando lo haces. Lleva unos minutos, una descarga puede seguir en segundo plano y puedes parar cuando quieras.",
    help: "Almend te permite chatear con los modelos de IA que elijas: uno que se ejecuta en este equipo, o un proveedor para el que añades una clave. Sus respuestas pueden ser erróneas o inventadas, así que comprueba todo lo importante. Almend recuerda hasta dónde llegaste en el recorrido, solo en este equipo.",
    take: "Hacer el recorrido",
    notNow: "Ahora no",
  },
  card: {
    heading: "Primeros pasos",
    showChecklist: "Mostrar la lista",
    collapseChecklist: "Contraer la lista",
    hide: "Ocultar Primeros pasos",
    progress: (done, of) => `${done} de ${of} esenciales hechos`,
    allDone: "Lo esencial está hecho.",
    essentials: "Esenciales",
    explore: "Explorar",
    startTour: "Empezar el recorrido",
    done: "Hecho",
    next: "Lo siguiente",
    later: (reason) => `Más tarde: ${reason}`,
    downloading: "Descargando",
    downloadingPercent: (percent) => `Descargando · ${percent} %`,
    reasons: { needsModel: "necesita un modelo", needsArtifact: "necesita un artefacto", whenToolAsks: "cuando una herramienta pregunta" },
  },
  coach: {
    step: (n, of) => `Paso ${n} de ${of}`,
    back: "Atrás",
    next: "Siguiente",
    skipForNow: "Omitir por ahora",
    skipTour: "Omitir recorrido",
  },
  toasts: {
    cantRead: "No se pudo leer en qué punto está el recorrido.",
    cantSave: "No se pudo guardar en qué punto está el recorrido.",
    stopped: "Recorrido detenido. Repítelo en {settingsPath}. Tu lista está en la barra lateral.",
    hidden: "Primeros pasos está oculto. Está en {settingsPath} si quieres recuperarlo.",
    undo: "Deshacer",
  },
  settings: {
    take: "Hacer el recorrido",
    replay: "Repetir el recorrido",
    about:
      "Un paseo corto por la aplicación real: obtener un modelo, enviar un mensaje, abrir un artefacto. No cambia nada por ti. Almend recuerda hasta dónde llegaste, solo en este equipo.",
  },
};
