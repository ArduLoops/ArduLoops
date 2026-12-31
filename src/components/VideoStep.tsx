import "./VideoStep.css";
import { useState } from "react";
import { useT } from "../i18n/i18n";
import { setVideoWindow, useVideoSource, useVideoWindow, videoReady } from "../lib/video";
import { VideoSourceFields } from "./VideoSourceFields";
import { VideoView } from "./VideoView";

/** Video: a setting of this app, not of the vehicle. The source, a preview, and the window. */
export function VideoStep() {
  const t = useT();
  const source = useVideoSource();
  const open = useVideoWindow();
  // A camera does not start by itself when the step opens.
  const [shown, setShown] = useState(false);
  const ready = videoReady(source);

  return (
    <div className="frs">
      <div className="ms-card">
        <div className="ms-card-head"><b>{t("Source")}</b></div>
        <VideoSourceFields />
      </div>

      <div className="ms-card">
        <div className="ms-card-head">
          <b>{t("Picture")}</b>
          <span className="vs-actions">
            <button type="button" className="frs-btn quiet sm" disabled={!ready || open} onClick={() => setShown(!shown)}>{shown && !open ? t("Stop the preview") : t("Preview")}</button>
            <button
              type="button"
              className="frs-btn primary sm"
              disabled={!ready && !open}
              onClick={() => {
                setShown(false);
                setVideoWindow(!open);
              }}
            >
              {open ? t("Close the window") : t("Open in a window")}
            </button>
          </span>
        </div>
        {shown && !open ? <div className="vs-preview"><VideoView /></div> : <p className="vs-text">{open ? t("The video is in its window. It stays open on every page.") : t("The video is off.")}</p>}
      </div>
      <p className="vs-text">{t("Do not fly or drive by this picture: its delay changes with the link.")}</p>
    </div>
  );
}
