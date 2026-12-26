import "./VideoSourceFields.css";
import { useEffect, useState } from "react";
import { IS_ANDROID } from "../config";
import { useT } from "../i18n/i18n";
import { allowCameras, listCameras, setVideoSource, useVideoSource, VIDEO_KINDS, type VideoKind } from "../lib/video";

const ALL: { kind: VideoKind; title: string; text: string }[] = [
  { kind: "camera", title: "USB or HDMI", text: "A USB video receiver, an HDMI capture stick, or a webcam. The system shows each of them as a camera." },
  { kind: "webrtc", title: "WebRTC", text: "A server such as MediaMTX on the companion computer. The least delay over a network." },
  { kind: "rtsp", title: "RTSP", text: "Network cameras and digital links with an rtsp:// address, such as SIYI and Herelink." },
  { kind: "udp", title: "UDP (OpenIPC)", text: "RTP video sent to a port of this device: OpenIPC, wfb-ng, OpenHD." },
];
const KINDS = ALL.filter((k) => VIDEO_KINDS.includes(k.kind));

/** What gives video to this source. `on` is where the link helps: a phone gets no desktop programs. */
const HELPERS: { kind: VideoKind; name: string; url: string; text: string; on?: "desktop" | "android" }[] = [
  { kind: "camera", name: "OBS Studio", url: "https://obsproject.com/", text: "Its virtual camera shows here any picture that OBS has.", on: "desktop" },
  { kind: "webrtc", name: "MediaMTX", url: "https://mediamtx.org/docs/kickoff/introduction", text: "Runs on the companion computer and gives a camera or an RTSP stream as WebRTC." },
  { kind: "rtsp", name: "MediaMTX", url: "https://mediamtx.org/docs/kickoff/introduction", text: "Gives one camera to several viewers, for a camera that takes only one." },
  { kind: "udp", name: "Aviateur", url: "https://github.com/OpenIPC/aviateur", text: "Receives wfb-ng on this computer through a USB Wi-Fi adapter. Turn on “Forward RTP” in it and enter the same port here.", on: "desktop" },
  { kind: "udp", name: "PixelPilot", url: "https://github.com/OpenIPC/PixelPilot", text: "Receives wfb-ng on another Android phone. Turn on “UDP Forwarding” in it with the address of this device. It stops when it is not on the screen, so it cannot share a phone with ArduLoops." },
  { kind: "udp", name: "wfb-ng", url: "https://github.com/svpcom/wfb-ng", text: "A ground station on a Linux board. It sends the video to the address set in it." },
  { kind: "udp", name: "OpenIPC APFPV", url: "https://docs.openipc.org/use-cases/fpv/apfpv/apfpv/", text: "The camera is an ordinary Wi-Fi network: no adapter and no other program. It sends the video to 192.168.0.10, so this device needs that address in its network." },
  { kind: "udp", name: "OpenHD", url: "https://openhdfpv.org/", text: "A ground station that sends the video on to connected devices." },
];

/** Where the video comes from: in the Setup step, and in the video window, since phones have no Setup. */
export function VideoSourceFields() {
  const t = useT();
  const source = useVideoSource();
  const kind = KINDS.find((k) => k.kind === source.kind) ?? KINDS[0];
  const helpers = HELPERS.filter((h) => h.kind === kind.kind && (!h.on || (h.on === "android") === IS_ANDROID));
  return (
    <div className="vs-source">
      <div className="vs-kinds" role="radiogroup" aria-label={t("Source")}>
        {KINDS.map((k) => (
          <button key={k.kind} type="button" role="radio" aria-checked={k.kind === source.kind} className={`frs-btn quiet${k.kind === source.kind ? " vs-on" : ""}`} onClick={() => setVideoSource({ kind: k.kind })}>
            {t(k.title)}
          </button>
        ))}
      </div>
      <p className="vs-text">{t(kind.text)}</p>
      {source.kind === "camera" ? <CameraField /> : null}
      {source.kind === "webrtc" ? (
        <Address label={t("Server address (WHEP)")} hint="http://192.168.1.10:8889/cam/whep" value={source.webrtc} onChange={(webrtc) => setVideoSource({ webrtc })} />
      ) : null}
      {source.kind === "rtsp" ? (
        <Address label={t("Stream address")} hint="rtsp://192.168.144.25:8554/main.264" value={source.rtsp} onChange={(rtsp) => setVideoSource({ rtsp })} />
      ) : null}
      {source.kind === "udp" ? (
        <>
          <label className="vs-field">
            {t("Port")}
            <input type="number" min={1} max={65535} value={source.port || ""} onChange={(ev) => setVideoSource({ port: Math.round(Number(ev.target.value)) || 0 })} />
          </label>
          <p className="vs-text">{t("Set the ground station to send the video to the address of this device and this port. H.264 works everywhere; H.265 depends on the system.")}</p>
        </>
      ) : null}
      {source.kind === "webrtc" || source.kind === "rtsp" ? <p className="vs-text">{t("A camera with a login: put name:password@ before the host. The address is kept on this device only, as plain text.")}</p> : null}
      <label className="vs-check">
        <input type="checkbox" checked={source.flip} onChange={(ev) => setVideoSource({ flip: ev.target.checked })} />
        {t("The camera is upside down")}
      </label>
      {helpers.length ? (
        <details className="vs-help">
          <summary>{t("Programs that work with this source")}</summary>
          <ul>
            {helpers.map((h) => (
              <li key={h.name}>
                <a href={h.url} target="_blank" rel="noreferrer">{h.name} ↗</a>
                <span>{t(h.text)}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </div>
  );
}

function Address({ label, hint, value, onChange }: { label: string; hint: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="vs-field wide">
      {label}
      <input type="text" inputMode="url" autoCapitalize="off" autoCorrect="off" spellCheck={false} placeholder={hint} value={value} onChange={(ev) => onChange(ev.target.value)} />
    </label>
  );
}

function CameraField() {
  const t = useT();
  const source = useVideoSource();
  const [cameras, setCameras] = useState<MediaDeviceInfo[] | null>(null);
  const [error, setError] = useState("");
  const [round, setRound] = useState(0);

  useEffect(() => {
    let live = true;
    const load = () => void listCameras().then((all) => live && setCameras(all), () => live && setCameras([]));
    load();
    navigator.mediaDevices?.addEventListener?.("devicechange", load);
    return () => {
      live = false;
      navigator.mediaDevices?.removeEventListener?.("devicechange", load);
    };
  }, [round]);

  if (!cameras) return null;
  const named = cameras.filter((c) => c.label);
  if (!named.length) {
    return (
      <div className="vs-field">
        <span>{cameras.length ? t("The names of the cameras are hidden until you allow the camera.") : t("No camera is connected.")}</span>
        <button
          type="button"
          className="frs-btn quiet"
          onClick={() =>
            void allowCameras().then(
              () => (setError(""), setRound((n) => n + 1)),
              (err: unknown) => setError(err instanceof Error ? err.message : String(err)),
            )
          }
        >
          {cameras.length ? t("Allow the camera") : t("Look again")}
        </button>
        {error ? <p className="vs-text bad">{t(error)}</p> : null}
      </div>
    );
  }
  const chosen = named.find((c) => c.deviceId === source.camera.id) ?? named.find((c) => c.label === source.camera.name);
  const absent = !chosen && !!source.camera.name;
  return (
    <label className="vs-field">
      {t("Camera")}
      <select
        value={chosen?.deviceId ?? ""}
        onChange={(ev) => {
          const c = named.find((x) => x.deviceId === ev.target.value);
          setVideoSource({ camera: { id: c?.deviceId ?? "", name: c?.label ?? "" } });
        }}
      >
        <option value="">{absent ? t("{name}: not connected", { name: source.camera.name }) : t("The first camera")}</option>
        {named.map((c) => <option key={c.deviceId} value={c.deviceId}>{c.label}</option>)}
      </select>
    </label>
  );
}
