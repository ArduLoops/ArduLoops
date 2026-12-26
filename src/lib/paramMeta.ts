import { useEffect, useState } from "react";
import { APP_HTTP } from "../mav/link";

/** Named values of each parameter that has them (`/param-meta`, from the firmware's parameter documentation). */
export type ParamValues = Record<string, Record<string, string> | undefined>;

const cache: Partial<Record<string, Promise<ParamValues>>> = {};

/** Named values of every parameter of a vehicle, fetched once per vehicle. Empty until it arrives or if it fails. */
export function useParamValues(vehicle: string): ParamValues {
  const [values, setValues] = useState<ParamValues>({});
  useEffect(() => {
    let live = true;
    cache[vehicle] ??= fetch(`${APP_HTTP}/param-meta?vehicle=${vehicle}`)
      .then((r) => (r.ok ? r.json() : null))
      .then((body: { params?: Record<string, { values?: Record<string, string> }> } | null) =>
        Object.fromEntries(Object.entries(body?.params ?? {}).filter(([, m]) => m.values).map(([name, m]) => [name, m.values])),
      )
      .catch(() => ({}));
    void cache[vehicle]!.then((v) => { if (live) setValues(v); });
    return () => { live = false; };
  }, [vehicle]);
  return values;
}

/** What the firmware's documentation says about a parameter. Its text is ArduPilot's own and stays in English. */
export type ParamDoc = { human?: string; doc?: string; min?: number | string | null; max?: number | string | null; units?: string; values?: Record<string, string> };

const docsCache: Partial<Record<string, Promise<Record<string, ParamDoc | undefined>>>> = {};

/** The documentation of every parameter of a vehicle, fetched once per vehicle. Empty until it arrives; a failed fetch is tried again by the next screen. */
export function useParamDocs(vehicle: string): Record<string, ParamDoc | undefined> {
  const [docs, setDocs] = useState<Record<string, ParamDoc | undefined>>({});
  useEffect(() => {
    let live = true;
    docsCache[vehicle] ??= fetch(`${APP_HTTP}/param-meta?vehicle=${vehicle}`)
      .then((r) => (r.ok ? r.json() : null))
      .then((body: { params?: Record<string, ParamDoc> } | null) => {
        if (!body?.params) throw new Error("no metadata");
        return body.params;
      })
      .catch(() => {
        delete docsCache[vehicle];
        return {};
      });
    void docsCache[vehicle]!.then((d) => { if (live) setDocs(d); });
    return () => { live = false; };
  }, [vehicle]);
  return docs;
}
