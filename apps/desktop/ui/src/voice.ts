// Microphone capture for dictation (ADR-0026 stage 1). The mic is open only between
// `start()` and `stop()`/`cancel()`; the samples stay in memory and go to Rust once, as one
// clip (16 kHz mono f32). Nothing is stored here.

export const SAMPLE_RATE = 16_000;

/** Why the microphone couldn't open, in the words the composer shows. */
export type MicProblem = "refused" | "missing" | "busy" | "other";

export function micProblem(e: unknown): MicProblem {
  const name = e instanceof DOMException ? e.name : "";
  if (name === "NotAllowedError" || name === "SecurityError") return "refused";
  if (name === "NotFoundError" || name === "OverconstrainedError") return "missing";
  if (name === "NotReadableError" || name === "AbortError") return "busy";
  return "other";
}

/** Joins captured buffers into one clip, cut at `maxSamples`. */
export function joinClip(parts: Float32Array[], maxSamples: number): Float32Array {
  const total = Math.min(
    maxSamples,
    parts.reduce((n, p) => n + p.length, 0),
  );
  const out = new Float32Array(total);
  let at = 0;
  for (const p of parts) {
    if (at >= total) break;
    const take = Math.min(p.length, total - at);
    out.set(p.subarray(0, take), at);
    at += take;
  }
  return out;
}

/** The loudness of a buffer, 0..1, for the level meter. */
export function level(buf: Float32Array): number {
  let sum = 0;
  for (const s of buf) sum += s * s;
  return Math.min(1, Math.sqrt(sum / Math.max(1, buf.length)) * 4);
}

export interface Capture {
  /** Closes the mic and returns the clip. */
  stop(): Float32Array;
  /** Closes the mic and drops what was heard. */
  cancel(): void;
}

/** Opens the microphone. `onLevel` follows the loudness; `onFull` fires at `maxSeconds`. */
export async function startCapture(
  maxSeconds: number,
  onLevel: (l: number) => void,
  onFull: () => void,
): Promise<Capture> {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
  });
  let ctx: AudioContext;
  try {
    ctx = new AudioContext({ sampleRate: SAMPLE_RATE });
  } catch (e) {
    for (const t of stream.getTracks()) t.stop();
    throw e;
  }
  const source = ctx.createMediaStreamSource(stream);
  // ScriptProcessor runs in every webview the app ships on without loading a worklet module
  // (which the app's CSP would have to allow).
  const node = ctx.createScriptProcessor(4096, 1, 1);
  const parts: Float32Array[] = [];
  const max = maxSeconds * SAMPLE_RATE;
  let heard = 0;
  let open = true;
  node.onaudioprocess = (ev) => {
    if (!open) return;
    const buf = new Float32Array(ev.inputBuffer.getChannelData(0));
    parts.push(buf);
    heard += buf.length;
    onLevel(level(buf));
    if (heard >= max) onFull();
  };
  source.connect(node);
  node.connect(ctx.destination);
  const close = () => {
    open = false;
    node.disconnect();
    source.disconnect();
    for (const t of stream.getTracks()) t.stop();
    void ctx.close();
  };
  return {
    stop() {
      close();
      const clip = joinClip(parts, max);
      for (const p of parts) p.fill(0);
      parts.length = 0;
      return clip;
    },
    cancel() {
      close();
      for (const p of parts) p.fill(0);
      parts.length = 0;
    },
  };
}
