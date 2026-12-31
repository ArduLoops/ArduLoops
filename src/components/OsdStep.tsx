import "./OsdStep.css";
import { useState, useSyncExternalStore } from "react";
import { useT } from "../i18n/i18n";
import { OSD_PROTOCOL, OSD_SCREENS, osdDrawn, osdElements, osdParam, osdSettings } from "../lib/osd";
import { useParamDocs } from "../lib/paramMeta";
import { send } from "../mav/cmd";
import { getSetupSnapshot, subscribe } from "../mav/store";
import { useStorePicked } from "../mav/view";
import { OsdEditor } from "./OsdEditor";
import { pnum, StepFooter, useParamDraft } from "./OutputSetup";
import { DocField, PORT_PARAMS, PortField } from "./ParamFields";
import { StepPreArm } from "./StepPreArm";
import { docsOf, vehicleOf } from "../lib/vehicle";

/** @RebootRequired in AP_OSD.cpp. */
const REBOOT = ["OSD_TYPE", "OSD_TYPE2", "OSD_FONT", "OSD_V_OFFSET", "OSD_H_OFFSET", ...PORT_PARAMS];

/** OSD: which display it is and its serial port, the shared settings, and the editor for the four screens. */
export function OsdStep() {
  const t = useT();
  const sample = useSyncExternalStore(subscribe, getSetupSnapshot, getSetupSnapshot);
  const armed = useStorePicked((s) => !!s.armed);
  const params = sample.params || {};
  const docs = useParamDocs(vehicleOf(sample.frame));
  const draft = useParamDraft(params);
  const [open, setOpen] = useState<number | null>(null);

  const stored = pnum(params, "OSD_TYPE");
  const types = ["OSD_TYPE", "OSD_TYPE2"].map((name) => Math.round(draft.value(name) ?? 0));
  const protocols = [...new Set(types.map((type) => OSD_PROTOCOL[type]).filter((p): p is number => p != null))];
  const settings = osdSettings(params);
  const hidden = stored != null && stored > 0 && pnum(params, "OSD1_ENABLE") == null;

  return (
    <div className="frs">
      <StepPreArm step="osd" />
      {!sample.ok ? <div className="frs-note info">{t("Connect a vehicle to read its OSD.")}</div> : null}

      {stored != null ? <div className="ms-card">
        <div className="ms-card-head"><b>{t("Display")}</b></div>
        <DocField draft={draft} name="OSD_TYPE" doc={docs.OSD_TYPE} label={t("OSD type")} />
        {types[0] ? <DocField draft={draft} name="OSD_TYPE2" doc={docs.OSD_TYPE2} label={t("Second OSD")} /> : null}
        {protocols.map((protocol) => (
          <PortField
            key={protocol}
            draft={draft}
            params={params}
            docs={docs}
            protocol={protocol}
            label={t("Port the goggles are wired to")}
            none={t("No serial port speaks this protocol, so the display gets nothing.")}
          />
        ))}
      </div> : null}

      {hidden ? (
        <div className="frs-note info pf-unread">
          <span>{t("The OSD is on, but its settings have not been read yet.")}</span>
          <button type="button" className="frs-btn quiet" onClick={() => send({ op: "params_list" })}>{t("Read the parameters")}</button>
        </div>
      ) : null}

      {stored && !hidden ? (
        <>
          <div className="ms-card">
            <div className="ms-card-head">
              <b>{t("Screens")}</b>
              <button type="button" className="frs-btn primary sm" onClick={() => setOpen(1)}>{t("Open the editor")}</button>
            </div>
            {OSD_SCREENS.filter((n) => pnum(params, `OSD${n}_ENABLE`) != null).map((n) => {
              const on = pnum(params, `OSD${n}_ENABLE`) !== 0;
              const shown = on ? osdElements(params, n).filter((id) => pnum(params, osdParam(n, id, "EN")) !== 0 && osdDrawn(docs[osdParam(n, id, "EN")]?.doc, (name) => pnum(params, name))).length : 0;
              return (
                <div key={n} className="ms-wstep">
                  <span className={`ms-dot${on ? " done" : ""}`} />
                  <span className="ms-wstep-copy"><b>{t("Screen {n}", { n })}</b><span>{on ? t("Elements shown: {n}", { n: shown }) : t("Off")}</span></span>
                  <button type="button" className="frs-btn quiet" onClick={() => setOpen(n)}>{t("Edit")}</button>
                </div>
              );
            })}
          </div>
          {settings.general.length ? (
            <div className="ms-card">
              <div className="ms-card-head"><b>{t("General")}</b></div>
              <div className="osds-fields">{settings.general.map((name) => <DocField key={name} draft={draft} name={name} doc={docs[name]} />)}</div>
            </div>
          ) : null}
          {settings.warnings.length ? (
            <div className="ms-card">
              <div className="ms-card-head"><b>{t("Warnings")}</b><span className="ms-fix">{t("A value past its limit blinks")}</span></div>
              <div className="osds-fields">{settings.warnings.map((name) => <DocField key={name} draft={draft} name={name} doc={docs[name]} />)}</div>
            </div>
          ) : null}
        </>
      ) : null}

      <StepFooter draft={draft} armed={armed} ok={sample.ok} guide={`${docsOf(vehicleOf(sample.frame))}/common-osd-overview.html`} guideLabel="OSD guide" rebootNames={REBOOT} />
      {open != null ? <OsdEditor key={open} start={open} onClose={() => setOpen(null)} /> : null}
    </div>
  );
}
