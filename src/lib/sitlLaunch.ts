import { useEffect, useState } from "react";
import { APP_HTTP } from "../config";
import { useStorePicked } from "../mav/view";
import type { Vehicle } from "./vehicle";

/** A file a SITL run reads from its working directory: the model file, the `--defaults` parameters. */
export type SitlLaunchFile = { name: string; path: string; text: string };

/** What the bridge started a SITL run with, from `GET /sitl/launch`. The assistant's starts are here too. */
export type SitlLaunchInfo = {
  gen: number;
  started_ms: number;
  vehicle: Vehicle;
  engine: "native" | "wasm";
  model: string;
  model_arg: string;
  options: string[];
  home: string;
  speedup: number;
  wipe: boolean;
  program: string;
  args: string[];
  cwd: string;
  /** One shell line for the same native run; empty for WebAssembly. */
  command: string;
  files: SitlLaunchFile[];
};

export async function fetchSitlLaunch(): Promise<SitlLaunchInfo | null> {
  try {
    const res = await fetch(`${APP_HTTP}/sitl/launch`);
    if (!res.ok) return null;
    const body = (await res.json()) as SitlLaunchInfo | null;
    return body && typeof body.started_ms === "number" ? body : null;
  } catch {
    return null;
  }
}

/** The current run's launch; read again whenever a new run starts. */
export function useSitlLaunch(): SitlLaunchInfo | null {
  const at = useStorePicked((s) => s.sitl_launch_at ?? 0);
  const [info, setInfo] = useState<SitlLaunchInfo | null>(null);
  useEffect(() => {
    if (!at) {
      setInfo(null);
      return;
    }
    let live = true;
    void fetchSitlLaunch().then((next) => {
      if (live) setInfo(next);
    });
    return () => {
      live = false;
    };
  }, [at]);
  return info;
}
