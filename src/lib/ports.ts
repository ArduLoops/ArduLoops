import { useEffect, useState } from "react";
import { APP_HTTP } from "../mav/link";

/** A serial port the bridge sees; `ardupilot` when its USB descriptor names ArduPilot. */
export type Port = { name: string; label: string; ardupilot?: boolean };

/** The serial ports, asked every 3 s while the page is visible. `on` false asks nothing. */
export function usePorts(on = true): Port[] {
  const [ports, setPorts] = useState<Port[]>([]);
  useEffect(() => {
    if (!on) return;
    let live = true;
    const load = () => {
      if (document.visibilityState !== "visible") return;
      void fetch(`${APP_HTTP}/ports`, { cache: "no-store" })
        .then((r) => (r.ok ? r.json() : Promise.reject()))
        .then((rows: unknown) => {
          if (!live || !Array.isArray(rows)) return;
          const next = rows.filter((r): r is Port => !!r && typeof r === "object" && typeof (r as Port).name === "string");
          setPorts((prev) => (JSON.stringify(prev) === JSON.stringify(next) ? prev : next));
        })
        .catch(() => {});
    };
    load();
    const timer = window.setInterval(load, 3000);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [on]);
  return ports;
}

/** The device name from the port label, without the COM name it repeats. */
export function portTitle(port: Port): string {
  const label = (port.label || "").trim();
  const rest = label.toLowerCase().startsWith(port.name.toLowerCase())
    ? label.slice(port.name.length).replace(/^[\s—-]+/, "")
    : label;
  return rest && rest.toLowerCase() !== port.name.toLowerCase() ? rest : "";
}
