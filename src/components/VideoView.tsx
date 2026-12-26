import "./VideoView.css";
import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n/i18n";
import { playVideo, setVideoWindow, useVideoSource, useVideoWindow, videoReady, type VideoState } from "../lib/video";
import { FloatWindow } from "./FloatWindow";
import { VideoSourceFields } from "./VideoSourceFields";

const VIDEO_PLACE = { kind: "video", payload: {} } as const;

/** The chosen source, playing. It fills its box and keeps the picture's shape. */
export function VideoView() {
  const t = useT();
  const source = useVideoSource();
  const video = useRef<HTMLVideoElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [now, setNow] = useState<VideoState>({ state: "connecting" });
  const [codec, setCodec] = useState("");
  const [size, setSize] = useState("");
  const drawn = source.kind === "rtsp" || source.kind === "udp";
  const ready = videoReady(source);
  // Only what the player uses starts it again.
  const key = JSON.stringify([source.kind, source.kind === "camera" ? source.camera : source.kind === "udp" ? source.port : source[source.kind]]);

  useEffect(() => {
    setCodec("");
    setSize("");
    if (!ready || !video.current || !canvas.current) return;
    // Typing an address must not try every letter of it.
    let stop = () => {};
    const timer = window.setTimeout(() => {
      if (video.current && canvas.current) stop = playVideo(source, { video: video.current, canvas: canvas.current, onState: setNow, onCodec: setCodec });
    }, 300);
    return () => {
      window.clearTimeout(timer);
      stop();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, ready]);

  // Size and frame rate, counted from what is really shown.
  useEffect(() => {
    if (now.state !== "playing") return;
    let last = -1;
    const timer = window.setInterval(() => {
      const v = video.current;
      const c = canvas.current;
      const [w, h] = drawn ? [c?.width ?? 0, c?.height ?? 0] : [v?.videoWidth ?? 0, v?.videoHeight ?? 0];
      const total = drawn ? -1 : (v?.getVideoPlaybackQuality?.().totalVideoFrames ?? -1);
      const fps = last >= 0 && total >= last ? ` · ${total - last} fps` : "";
      last = total;
      setSize(w ? `${w}×${h}${fps}` : "");
    }, 1000);
    return () => window.clearInterval(timer);
  }, [now.state, drawn]);

  const said = !ready
    ? t("Choose a source.")
    : now.state === "connecting"
      ? t("Connecting…")
      : now.state === "waiting"
        ? t(now.text ?? "Connected. Waiting for the picture.")
        : now.state === "error"
          ? t(now.text ?? "The video stopped.")
          : "";
  return (
    <div className={`video-view${source.flip ? " flip" : ""}`}>
      <video ref={video} hidden={drawn} muted playsInline autoPlay />
      <canvas ref={canvas} hidden={!drawn} />
      {said ? (
        <div className={`video-said${now.state === "error" ? " bad" : ""}`} role="status">
          <span>{said}</span>
          {now.state === "error" && now.detail ? <small>{now.detail}</small> : null}
          {now.state === "error" && ready && !now.final ? <small>{t("Trying again.")}</small> : null}
        </div>
      ) : null}
      {now.state === "playing" && (codec || size) ? <span className="video-info">{[codec, size].filter(Boolean).join(" · ")}</span> : null}
    </div>
  );
}

export function VideoWindow({ onClose, detached = false }: { onClose: () => void; detached?: boolean }) {
  const t = useT();
  const ready = videoReady(useVideoSource());
  const [setup, setSetup] = useState(!ready);
  const gear = (
    <button type="button" aria-pressed={setup} aria-label={t("Video source")} title={t("Video source")} onClick={() => setSetup(!setup)}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
        <path d="M2 5h5M11 5h3M2 11h3M9 11h5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
        <circle cx="9" cy="5" r="1.8" fill="none" stroke="currentColor" strokeWidth="1.4" />
        <circle cx="7" cy="11" r="1.8" fill="none" stroke="currentColor" strokeWidth="1.4" />
      </svg>
    </button>
  );
  return (
    <FloatWindow title={t("Video")} head={gear} className={`video-win${setup ? " setup" : ""}`} onClose={onClose} detached={detached} detach={{ ...VIDEO_PLACE, title: t("Video") }}>
      {setup ? <div className="video-setup"><VideoSourceFields /></div> : null}
      <VideoView />
    </FloatWindow>
  );
}

/** The window over the app: it stays open on every page. */
export function VideoWindowHost() {
  return useVideoWindow() ? <VideoWindow onClose={() => setVideoWindow(false)} /> : null;
}
