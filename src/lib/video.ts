/**
 * Live video: where it comes from, and the players for it.
 * - A camera (webcam, USB video receiver, HDMI capture stick) and WebRTC play in a <video> element.
 * - RTSP and RTP over UDP come through the bridge as whole H.264/H.265 frames (src-tauri/src/video.rs) and are
 *   decoded here with WebCodecs, onto a <canvas>, with no buffer in between.
 */
import { useSyncExternalStore } from "react";
import { APP_HTTP, IS_ANDROID } from "../config";

export type VideoKind = "camera" | "webrtc" | "rtsp" | "udp";
/** Android has no camera source: the app there does not ask for the camera permission (owner, 2026-12-26). */
export const VIDEO_KINDS: VideoKind[] = IS_ANDROID ? ["webrtc", "rtsp", "udp"] : ["camera", "webrtc", "rtsp", "udp"];

export type VideoSource = {
  kind: VideoKind;
  /** The device id is this page's own and can change; the name finds the camera again. */
  camera: { id: string; name: string };
  webrtc: string;
  rtsp: string;
  port: number;
  /** The camera hangs upside down. */
  flip: boolean;
};

/** wfb-ng, OpenIPC and OpenHD all send to 5600. */
const DEFAULT: VideoSource = { kind: VIDEO_KINDS[0], camera: { id: "", name: "" }, webrtc: "", rtsp: "", port: 5600, flip: false };
const KEY = "arduloops.video";

let source = read();
/** The window over the app. The detached one is a page of its own. */
let windowOpen = false;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((fn) => fn());

function read(): VideoSource {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) || "{}") as Partial<VideoSource>;
    const kind = VIDEO_KINDS.includes(raw.kind as VideoKind) ? (raw.kind as VideoKind) : DEFAULT.kind;
    return { ...DEFAULT, ...raw, kind, camera: { ...DEFAULT.camera, ...raw.camera } };
  } catch {
    return DEFAULT;
  }
}

// The step in the main window changes what the detached window shows.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (ev) => {
    if (ev.key !== KEY) return;
    source = read();
    tell();
  });
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function useVideoSource(): VideoSource {
  return useSyncExternalStore(subscribe, () => source, () => source);
}

export function setVideoSource(next: Partial<VideoSource>): void {
  source = { ...source, ...next };
  try {
    localStorage.setItem(KEY, JSON.stringify(source));
  } catch {
    /* storage blocked: it holds until the page closes */
  }
  tell();
}

export function useVideoWindow(): boolean {
  return useSyncExternalStore(subscribe, () => windowOpen, () => windowOpen);
}

export function setVideoWindow(on: boolean): void {
  windowOpen = on;
  tell();
}

/** Whether the chosen kind has what it needs. A camera needs nothing: the first one is taken. */
export function videoReady(s: VideoSource): boolean {
  if (s.kind === "webrtc") return !!s.webrtc.trim();
  if (s.kind === "rtsp") return !!s.rtsp.trim();
  if (s.kind === "udp") return s.port >= 1 && s.port <= 65535;
  return true;
}

/** `text` is an English phrase for t(). `detail` is shown as it is. */
export type VideoState = { state: "connecting" | "waiting" | "playing" | "error"; text?: string; detail?: string; /** Not tried again. */ final?: boolean };

export type VideoPlayer = {
  video: HTMLVideoElement;
  canvas: HTMLCanvasElement;
  onState: (s: VideoState) => void;
  /** The codec name, when this side knows it. */
  onCodec: (name: string) => void;
};

class VideoError extends Error {
  constructor(
    text: string,
    readonly detail?: string,
    readonly final = false,
  ) {
    super(text);
  }
}

/** Play until the returned function is called. A source that fails or stops is tried again, but not after a refused camera. */
export function playVideo(s: VideoSource, out: VideoPlayer): () => void {
  const stop = new AbortController();
  void (async () => {
    while (!stop.signal.aborted) {
      out.onState({ state: "connecting" });
      try {
        if (s.kind === "camera") await playCamera(s.camera, out, stop.signal);
        else if (s.kind === "webrtc") await playWhep(s.webrtc.trim(), out, stop.signal);
        else await playBridge(s.kind === "udp" ? { kind: "udp", port: s.port } : { kind: "rtsp", url: s.rtsp.trim() }, out, stop.signal);
      } catch (err) {
        if (stop.signal.aborted) return;
        const known = err instanceof VideoError ? err : new VideoError("The video stopped.", String(err));
        out.onState({ state: "error", text: known.message, detail: known.detail, final: known.final });
        // Asking for the camera again and again is no use after a refusal.
        if (known.final) return;
      }
      await pause(3000, stop.signal);
    }
  })();
  return () => stop.abort();
}

function pause(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((done) => {
    const timer = window.setTimeout(done, ms);
    signal.addEventListener("abort", () => (window.clearTimeout(timer), done()), { once: true });
  });
}

// ---- Cameras

export async function listCameras(): Promise<MediaDeviceInfo[]> {
  const all = (await navigator.mediaDevices?.enumerateDevices()) ?? [];
  return all.filter((d) => d.kind === "videoinput");
}

/** Ask for the camera permission: without it the browser hides the names of the cameras. */
export async function allowCameras(): Promise<void> {
  const stream = await openCamera(true);
  stream.getTracks().forEach((track) => track.stop());
}

async function openCamera(video: MediaTrackConstraints | true): Promise<MediaStream> {
  if (!navigator.mediaDevices?.getUserMedia) throw new VideoError("This system gives the app no cameras.");
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ video, audio: false });
    // The permission shows the names of the cameras, but the browser sends no event for that.
    navigator.mediaDevices.dispatchEvent(new Event("devicechange"));
    return stream;
  } catch (err) {
    const name = err instanceof DOMException ? err.name : "";
    if (name === "NotAllowedError") throw new VideoError("The app is not allowed to use the camera. Allow it in the browser or system settings.", undefined, true);
    if (name === "NotFoundError" || name === "OverconstrainedError") throw new VideoError("This camera is not connected.");
    if (name === "NotReadableError" || name === "AbortError") throw new VideoError("The camera does not start. Another program may use it.");
    throw err;
  }
}

async function playCamera(camera: VideoSource["camera"], out: VideoPlayer, signal: AbortSignal): Promise<void> {
  const known = await listCameras();
  const device = known.find((d) => d.deviceId && d.deviceId === camera.id) ?? known.find((d) => d.label && d.label === camera.name);
  // With names visible, a chosen camera that is absent is unplugged: do not show another one in its place.
  if (camera.name && !device && known.some((d) => d.label)) throw new VideoError("This camera is not connected.");
  const stream = await openCamera({
    ...(device ? { deviceId: { exact: device.deviceId } } : {}),
    width: { ideal: 1920 },
    height: { ideal: 1080 },
    frameRate: { ideal: 60 },
  });
  await playStream(stream, out, signal, new Promise((done) => stream.getVideoTracks()[0]?.addEventListener("ended", () => done("The camera was disconnected."))));
}

/** Show a stream until it ends (`over` says why) or the player is stopped. */
async function playStream(stream: MediaStream, out: VideoPlayer, signal: AbortSignal, over: Promise<string>): Promise<void> {
  const { video } = out;
  const playing = () => out.onState({ state: "playing" });
  const stopped = new Promise<null>((done) => (signal.aborted ? done(null) : signal.addEventListener("abort", () => done(null), { once: true })));
  video.addEventListener("playing", playing);
  try {
    if (!signal.aborted) {
      video.srcObject = stream;
      // Autoplay of a muted video is allowed; a rejected play() here is the element being taken away.
      void video.play().catch(() => {});
    }
    const why = await Promise.race([over, stopped]);
    if (why) throw new VideoError(why);
  } finally {
    video.removeEventListener("playing", playing);
    stream.getTracks().forEach((track) => track.stop());
    if (video.srcObject === stream) video.srcObject = null;
  }
}

// ---- WebRTC (WHEP)

async function playWhep(url: string, out: VideoPlayer, signal: AbortSignal): Promise<void> {
  if (typeof RTCPeerConnection === "undefined") throw new VideoError("This system has no WebRTC.");
  const pc = new RTCPeerConnection();
  try {
    pc.addTransceiver("video", { direction: "recvonly" });
    const stream = new MediaStream();
    const over = new Promise<string>((done) => {
      pc.addEventListener("connectionstatechange", () => {
        if (pc.connectionState === "failed") done("The connection to the server failed.");
        else if (pc.connectionState === "disconnected" || pc.connectionState === "closed") done("The video stopped.");
      });
    });
    pc.addEventListener("track", (ev) => {
      stream.addTrack(ev.track);
      // Show a frame when it comes, not after a smoothing buffer.
      if ("jitterBufferTarget" in ev.receiver) ev.receiver.jitterBufferTarget = 0;
    });
    await pc.setLocalDescription(await pc.createOffer());
    // The whole offer at once: on a local network the candidates are there in a moment.
    if (pc.iceGatheringState !== "complete") {
      await Promise.race([new Promise<void>((done) => pc.addEventListener("icegatheringstatechange", () => pc.iceGatheringState === "complete" && done())), pause(1500, signal)]);
    }
    const res = await bridge("/video/whep", { url, sdp: pc.localDescription?.sdp ?? "" }, signal);
    const body = (await res.json()) as { sdp?: string; message?: string };
    if (!res.ok || !body.sdp) throw new VideoError(body.message ?? "The video stopped.");
    await pc.setRemoteDescription({ type: "answer", sdp: body.sdp });
    out.onState({ state: "waiting" });
    await playStream(stream, out, signal, over);
  } finally {
    pc.close();
  }
}

async function bridge(path: string, body: unknown, signal: AbortSignal): Promise<Response> {
  try {
    return await fetch(APP_HTTP + path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), signal });
  } catch (err) {
    if (signal.aborted) throw err;
    throw new VideoError("ArduLoops is not running on this device.");
  }
}

// ---- RTSP and UDP

const STATUS = 0;
const CONFIG = 1;
const FRAME = 2;

/** Splits the bridge's stream into its messages: a type, a u32 length, a body. */
export class MessageReader {
  private rest = new Uint8Array(0);

  push(chunk: Uint8Array): { kind: number; body: Uint8Array }[] {
    let buf = chunk;
    if (this.rest.length) {
      buf = new Uint8Array(this.rest.length + chunk.length);
      buf.set(this.rest);
      buf.set(chunk, this.rest.length);
    }
    const out: { kind: number; body: Uint8Array }[] = [];
    let at = 0;
    while (buf.length - at >= 5) {
      const n = new DataView(buf.buffer, buf.byteOffset + at + 1, 4).getUint32(0);
      if (buf.length - at - 5 < n) break;
      out.push({ kind: buf[at], body: buf.subarray(at + 5, at + 5 + n) });
      at += 5 + n;
    }
    this.rest = buf.slice(at);
    return out;
  }
}

const codecName = (codec: string) => (codec.startsWith("avc") ? "H.264" : "H.265");

async function playBridge(ask: { kind: "udp"; port: number } | { kind: "rtsp"; url: string }, out: VideoPlayer, signal: AbortSignal): Promise<void> {
  if (typeof VideoDecoder === "undefined") throw new VideoError("This system cannot decode this video here.");
  const res = await bridge("/video", ask, signal);
  if (!res.ok || !res.body) throw new VideoError(((await res.json().catch(() => ({}))) as { message?: string }).message ?? "The video stopped.");
  out.onState({ state: "waiting" });

  const ctx = out.canvas.getContext("2d", { desynchronized: true });
  let codec = "";
  let decoder: VideoDecoder | null = null;
  let needKey = true;
  let shown = 0;
  let failures = 0;

  function draw(frame: VideoFrame) {
    const { canvas } = out;
    if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
      canvas.width = frame.displayWidth;
      canvas.height = frame.displayHeight;
    }
    ctx?.drawImage(frame, 0, 0, canvas.width, canvas.height);
    frame.close();
    failures = 0;
    if (!shown) out.onState({ state: "playing" });
    shown = performance.now();
  }

  function start() {
    if (decoder && decoder.state !== "closed") decoder.close();
    needKey = true;
    decoder = new VideoDecoder({
      output: draw,
      // A damaged frame closes the decoder. The next key frame starts a new one.
      error: () => {
        failures += 1;
        decoder = null;
        needKey = true;
      },
    });
    decoder.configure({ codec, optimizeForLatency: true });
  }

  const reader = res.body.getReader();
  const messages = new MessageReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) throw new VideoError("The video stopped.");
      for (const { kind, body } of messages.push(value)) {
        if (kind === STATUS) {
          const said = JSON.parse(new TextDecoder().decode(body)) as { state: string; message?: string; note?: string };
          if (said.state === "error") throw new VideoError(said.message ?? "The video stopped.");
          if (failures > 5) throw new VideoError("This system cannot decode this video.", codec);
          if (said.note) out.onState({ state: "waiting", text: said.note });
          else if (shown && performance.now() - shown > 2500) {
            shown = 0;
            out.onState({ state: "waiting", text: "No video for a while." });
          }
        } else if (kind === CONFIG) {
          codec = (JSON.parse(new TextDecoder().decode(body)) as { codec: string }).codec;
          out.onCodec(codecName(codec));
          const { supported } = await VideoDecoder.isConfigSupported({ codec, optimizeForLatency: true }).catch(() => ({ supported: false }));
          if (!supported) {
            if (codec.startsWith("avc")) throw new VideoError("This system cannot decode this video.", codec);
            throw new VideoError("This system cannot decode H.265. Set the camera to H.264.");
          }
          start();
        } else if (kind === FRAME && codec) {
          const key = !!(body[0] & 1);
          if (needKey && !key) continue;
          if (!decoder) start();
          const d = decoder as VideoDecoder | null;
          if (!d) continue;
          // The decoder cannot keep up: skip to the next key frame and do not let the delay grow.
          if (d.decodeQueueSize > 30 && !key) {
            needKey = true;
            continue;
          }
          needKey = false;
          const timestamp = Number(new DataView(body.buffer, body.byteOffset + 1, 8).getBigUint64(0));
          d.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp, data: body.subarray(9) }));
        }
      }
    }
  } finally {
    void reader.cancel().catch(() => {});
    const d = decoder as VideoDecoder | null;
    if (d && d.state !== "closed") d.close();
  }
}
