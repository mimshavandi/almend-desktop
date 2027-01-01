// The stop notes in the app's languages (#1163), from `StopNote`. English is not here: it is the
// sentence dn-agent stored with the note. Written from that English; the German is "Sie", the
// French "vous", the Spanish and Italian "tú"/"tu", the Arabic masculine singular and the Persian
// polite "شما", as the first-run tour's text. For the native-speaker review.

import { dirOf, num, type Lang } from "./i18n";
import { parseStop, type StopNote } from "./stopNote";

/** The sentences of one language. Each takes the note's values already written for the language. */
interface Words {
  /** A tool name inside the sentence's quotation marks. */
  quote: (name: string) => string;
  minutes: (n: number, shown: string) => string;
  time_limit: (minutes: string) => string;
  token_limit: (limit: string) => string;
  length: string;
  repeated_call: (tool: string, times: string) => string;
  repeated_create: (tool: string, times: string) => string;
  model_failed: (tries: string) => string;
  tool_errors: (tries: string, tool: string) => string;
  /** `why` is the tool's own English, shown as it is. */
  tool_refused: (tries: string, tool: string, why: string) => string;
}

const NBSP = " ";

const de: Words = {
  quote: (s) => `„${s}“`,
  minutes: (n, s) => (n === 1 ? "1 Minute" : `${s} Minuten`),
  time_limit: (m) => `Angehalten: Diese Anfrage hat ihr Zeitlimit von ${m} erreicht. Was bis dahin erledigt war, bleibt erhalten.`,
  token_limit: (l) => `Diese Antwort wurde bei ihrem Limit von ${l} Tokens angehalten.`,
  length: "Das Modell hat sein Ausgabelimit erreicht, bevor es die Antwort beenden konnte.",
  repeated_call: (t, n) => `Angehalten: Das Modell hat ${n}-mal in dieser Anfrage ${t} mit derselben Eingabe aufgerufen und scheint festzustecken. Formulieren Sie Ihre Anfrage anders.`,
  repeated_create: (t, n) => `Angehalten: Das Modell hat in dieser Anfrage ${n}-mal mit ${t} etwas Neues erstellt, jedes Mal mit demselben Titel oder denselben Einstellungen und nur anderem Text, und scheint festzustecken. Was bisher entstanden ist, bleibt erhalten. Formulieren Sie Ihre Anfrage anders.`,
  model_failed: (n) => `Dieses Modell konnte nach ${n} Versuchen hintereinander nicht fertig werden. Ein größeres Modell kann es vielleicht besser: Wählen Sie ein anderes Modell und versuchen Sie es erneut.`,
  tool_errors: (n, t) => `Angehalten: ${n} Werkzeugaufrufe hintereinander sind fehlgeschlagen, zuletzt ${t}. Prüfen Sie das Werkzeug und versuchen Sie es dann erneut.`,
  tool_refused: (n, t, why) => `Angehalten: ${t} hat ${n} Aufrufe hintereinander abgelehnt. Begründung: ${why}. Die Anfrage passte nicht zu dem, was das Werkzeug erwartet. Formulieren Sie Ihre Anfrage anders.`,
};

const fr: Words = {
  quote: (s) => `«${NBSP}${s}${NBSP}»`,
  minutes: (n, s) => (n === 1 ? "1 minute" : `${s} minutes`),
  time_limit: (m) => `Arrêté${NBSP}: cette demande a atteint sa limite de temps de ${m}. Ce qui a été fait jusque-là est conservé.`,
  token_limit: (l) => `Cette réponse s’est arrêtée à sa limite de ${l} jetons.`,
  length: "Le modèle a atteint sa limite de sortie avant d’avoir fini sa réponse.",
  repeated_call: (t, n) => `Arrêté${NBSP}: le modèle a demandé ${t} avec la même entrée ${n} fois dans cette demande, il semble bloqué. Essayez de demander autrement.`,
  repeated_create: (t, n) => `Arrêté${NBSP}: le modèle a créé quelque chose de nouveau avec ${t} ${n} fois dans cette demande, chaque fois avec le même titre ou les mêmes réglages et seul le texte changeant, il semble bloqué. Ce qu’il a créé jusque-là est conservé. Essayez de demander autrement.`,
  model_failed: (n) => `Ce modèle n’a pas pu terminer après ${n} essais de suite. Un modèle plus grand ferait peut-être mieux${NBSP}: choisissez un autre modèle et réessayez.`,
  tool_errors: (n, t) => `Arrêté${NBSP}: ${n} appels d’outil de suite ont échoué, le dernier avec ${t}. Vérifiez l’outil, puis réessayez.`,
  tool_refused: (n, t, why) => `Arrêté${NBSP}: ${t} a refusé ${n} appels de suite. Motif${NBSP}: ${why}. La demande ne correspondait pas à ce que l’outil attend. Essayez de demander autrement.`,
};

const es: Words = {
  quote: (s) => `«${s}»`,
  minutes: (n, s) => (n === 1 ? "1 minuto" : `${s} minutos`),
  time_limit: (m) => `Detenido: esta solicitud alcanzó su límite de tiempo de ${m}. Lo que se hizo hasta entonces se conserva.`,
  token_limit: (l) => `Esta respuesta se detuvo en su límite de ${l} tokens.`,
  length: "El modelo alcanzó su límite de salida antes de terminar la respuesta.",
  repeated_call: (t, n) => `Detenido: el modelo pidió ${t} con la misma entrada ${n} veces en esta solicitud, así que parece atascado. Prueba a pedirlo de otra manera.`,
  repeated_create: (t, n) => `Detenido: el modelo creó algo nuevo con ${t} ${n} veces en esta solicitud, cada vez con el mismo título o los mismos ajustes y solo cambiando el texto, así que parece atascado. Lo que creó hasta ahora se conserva. Prueba a pedirlo de otra manera.`,
  model_failed: (n) => `Este modelo no pudo terminar tras ${n} intentos seguidos. Un modelo más grande puede hacerlo mejor: elige otro modelo e inténtalo de nuevo.`,
  tool_errors: (n, t) => `Detenido: fallaron ${n} llamadas seguidas a herramientas, la última a ${t}. Revisa la herramienta y vuelve a intentarlo.`,
  tool_refused: (n, t, why) => `Detenido: ${t} rechazó ${n} llamadas seguidas. Motivo: ${why}. La solicitud no encajaba con lo que la herramienta espera. Prueba a pedirlo de otra manera.`,
};

const it: Words = {
  quote: (s) => `«${s}»`,
  minutes: (n, s) => (n === 1 ? "1 minuto" : `${s} minuti`),
  time_limit: (m) => `Interrotto: questa richiesta ha raggiunto il suo limite di tempo di ${m}. Ciò che è stato fatto fino a quel momento viene conservato.`,
  token_limit: (l) => `Questa risposta si è fermata al suo limite di ${l} token.`,
  length: "Il modello ha raggiunto il suo limite di output prima di finire la risposta.",
  repeated_call: (t, n) => `Interrotto: il modello ha chiesto ${t} con lo stesso input ${n} volte in questa richiesta, quindi sembra bloccato. Prova a chiedere in un altro modo.`,
  repeated_create: (t, n) => `Interrotto: il modello ha creato qualcosa di nuovo con ${t} ${n} volte in questa richiesta, ogni volta con lo stesso titolo o le stesse impostazioni e cambiando solo il testo, quindi sembra bloccato. Ciò che ha creato finora viene conservato. Prova a chiedere in un altro modo.`,
  model_failed: (n) => `Questo modello non è riuscito a finire dopo ${n} tentativi di fila. Un modello più grande potrebbe riuscirci meglio: scegli un altro modello e riprova.`,
  tool_errors: (n, t) => `Interrotto: ${n} chiamate a strumenti di fila sono fallite, l’ultima a ${t}. Controlla lo strumento, poi riprova.`,
  tool_refused: (n, t, why) => `Interrotto: ${t} ha rifiutato ${n} chiamate di fila. Motivo: ${why}. La richiesta non corrispondeva a ciò che lo strumento si aspetta. Prova a chiedere in un altro modo.`,
};

const ar: Words = {
  quote: (s) => `«${s}»`,
  minutes: (n, s) => (n === 1 ? "دقيقة واحدة" : n === 2 ? "دقيقتان" : n >= 3 && n <= 10 ? `${s} دقائق` : `${s} دقيقة`),
  time_limit: (m) => `تم الإيقاف: بلغ هذا الطلب حدّه الزمني وهو ${m}. ما أُنجز حتى ذلك الحين محفوظ.`,
  token_limit: (l) => `توقفت هذه الإجابة عند حدّها وهو ${l} رمز.`,
  length: "بلغ النموذج حدّ المخرجات قبل أن يُنهي إجابته.",
  repeated_call: (t, n) => `تم الإيقاف: طلب النموذج ${t} بالمدخل نفسه ${n} مرات في هذا الطلب، ويبدو أنه عالق. جرّب أن تطلب بطريقة أخرى.`,
  repeated_create: (t, n) => `تم الإيقاف: أنشأ النموذج شيئًا جديدًا باستخدام ${t} ${n} مرات في هذا الطلب، وفي كل مرة بالعنوان نفسه أو الإعدادات نفسها مع تغيّر النص فقط، ويبدو أنه عالق. ما أنشأه حتى الآن محفوظ. جرّب أن تطلب بطريقة أخرى.`,
  model_failed: (n) => `لم يتمكن هذا النموذج من الإنهاء بعد ${n} محاولات متتالية. قد يكون نموذج أكبر أفضل: اختر نموذجًا آخر وحاول مرة أخرى.`,
  tool_errors: (n, t) => `تم الإيقاف: فشل ${n} من استدعاءات الأدوات على التوالي، وكان آخرها ${t}. تحقّق من الأداة ثم حاول مرة أخرى.`,
  tool_refused: (n, t, why) => `تم الإيقاف: رفضت ${t} ${n} استدعاءات متتالية. السبب: ${why}. لم يتوافق الطلب مع ما تتوقعه الأداة. جرّب أن تطلب بطريقة أخرى.`,
};

const fa: Words = {
  quote: (s) => `«${s}»`,
  minutes: (n, s) => (n === 1 ? "۱ دقیقه" : `${s} دقیقه`),
  time_limit: (m) => `متوقف شد: این درخواست به محدودیت زمانی خود، یعنی ${m}، رسید. آنچه تا آن لحظه انجام شده بود نگه داشته می‌شود.`,
  token_limit: (l) => `این پاسخ در محدودیت ${l} توکنی خود متوقف شد.`,
  length: "مدل پیش از آنکه پاسخش را تمام کند به محدودیت خروجی خود رسید.",
  repeated_call: (t, n) => `متوقف شد: مدل در این درخواست ${n} بار با ورودی یکسان ${t} را فراخوانی کرد و به نظر می‌رسد گیر کرده است. به شکل دیگری بپرسید.`,
  repeated_create: (t, n) => `متوقف شد: مدل در این درخواست ${n} بار با ${t} چیز تازه‌ای ساخت، هر بار با همان عنوان یا همان تنظیمات و فقط با متن متفاوت، و به نظر می‌رسد گیر کرده است. آنچه تا اینجا ساخته نگه داشته می‌شود. به شکل دیگری بپرسید.`,
  model_failed: (n) => `این مدل پس از ${n} تلاش پیاپی نتوانست کار را تمام کند. شاید مدل بزرگ‌تری بهتر عمل کند: مدل دیگری انتخاب کنید و دوباره تلاش کنید.`,
  tool_errors: (n, t) => `متوقف شد: ${n} فراخوانی پیاپی ابزار ناموفق بود و آخرین آن ${t} بود. ابزار را بررسی کنید و دوباره تلاش کنید.`,
  tool_refused: (n, t, why) => `متوقف شد: ${t} ${n} فراخوانی پیاپی را رد کرد. دلیل: ${why}. درخواست با آنچه ابزار انتظار دارد سازگار نبود. درخواست خود را به شکل دیگری بنویسید.`,
};

const ja: Words = {
  quote: (s) => `「${s}」`,
  minutes: (_n, s) => `${s}分`,
  time_limit: (m) => `停止しました：このリクエストは制限時間の${m}に達しました。それまでに完了した内容は保持されます。`,
  token_limit: (l) => `この回答は、上限の${l}トークンで停止しました。`,
  length: "モデルは、回答を最後まで書き終える前に、出力の上限に達しました。",
  repeated_call: (t, n) => `停止しました：このリクエストで、モデルが同じ入力で${t}を${n}回呼び出しており、行き詰まっているようです。別の言い方でお試しください。`,
  repeated_create: (t, n) => `停止しました：このリクエストで、モデルが${t}を使って新しいものを${n}回作成しました。毎回タイトルや設定は同じで、本文だけが違っており、行き詰まっているようです。ここまでに作成された内容は保持されます。別の言い方でお試しください。`,
  model_failed: (n) => `このモデルは、${n}回続けて試しても完了できませんでした。より大きなモデルのほうがうまくいくかもしれません。別のモデルを選んで、もう一度お試しください。`,
  tool_errors: (n, t) => `停止しました：ツールの呼び出しが${n}回続けて失敗しました。最後は${t}です。ツールを確認してから、もう一度お試しください。`,
  tool_refused: (n, t, why) => `停止しました：${t}が${n}回続けて呼び出しを拒否しました。理由：${why}。リクエストがツールの想定する形式に合いませんでした。別の言い方でお試しください。`,
};

const WORDS: Record<Exclude<Lang, "en">, Words> = { de, fr, es, it, ar, fa, ja };

/** A name from the model keeps its own direction inside a sentence that reads the other way. */
const isolate = (s: string) => `⁨${s}⁩`;

/** 200000 as "200,000", with the language's separator and digits. */
function grouped(n: number, lang: Lang): string {
  const sep = lang === "de" || lang === "es" || lang === "it" ? "." : lang === "fr" ? "\u202f" : lang === "ar" || lang === "fa" ? "٬" : ",";
  const s = String(n).replace(/\B(?=(\d{3})+(?!\d))/g, sep);
  return lang === "ar" || lang === "fa" ? s.replace(/\d/g, (d) => num(Number(d), lang)) : s;
}

/** The sentence for a note, or null for English (which shows the stored sentence). */
export function stopSentence(note: StopNote, lang: Lang): string | null {
  if (lang === "en") return null;
  const w = WORDS[lang];
  switch (note.code) {
    case "time_limit":
      return w.time_limit(w.minutes(note.minutes, num(note.minutes, lang)));
    case "token_limit":
      return w.token_limit(grouped(note.limit, lang));
    case "length":
      return w.length;
    case "repeated_call":
    case "repeated_create":
      return w[note.code](w.quote(isolate(note.tool)), num(note.times, lang));
    case "model_failed":
      return w.model_failed(num(note.tries, lang));
    case "tool_errors":
      return w.tool_errors(num(note.tries, lang), w.quote(isolate(note.tool)));
    case "tool_refused":
      return w.tool_refused(num(note.tries, lang), w.quote(isolate(note.tool)), isolate(note.why));
  }
}

/** What a message's `error` says, and in which language and direction to show it. */
export interface StopView {
  note: StopNote | null;
  text: string;
  lang: Lang;
  dir: "ltr" | "rtl";
}

export function stopView(error: string, lang: Lang, status: string): StopView {
  const { note, text } = parseStop(error, status);
  const sentence = note === null ? null : stopSentence(note, lang);
  // The stored sentence and a plain error are English, whatever language the app reads.
  return sentence === null
    ? { note, text, lang: "en", dir: "ltr" }
    : { note, text: sentence, lang, dir: dirOf(lang) };
}
