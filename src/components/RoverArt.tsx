import "./PlaneAirframeStep.css";
import "./RoverArt.css";
import { useT } from "../i18n/i18n";
import type { PlanRow } from "../lib/outputPlan";
import { OMNI_SEATS, driveName, omniTurn, type DriveKind, type RoverClass } from "../lib/roverDrive";

function seat(deg: number): [number, number] {
  const a = (deg * Math.PI) / 180;
  return [60 + 32 * Math.sin(a), 50 - 32 * Math.cos(a)];
}

/** Where each use's output tag sits (viewBox 0 -12 120 112). */
function tagAt(key: string, kind: DriveKind, cls: RoverClass): [number, number] | null {
  const omni = OMNI_SEATS[kind];
  if (omni) {
    const n = Number(key.replace("motor", ""));
    return omni[n - 1] == null ? null : seat(omni[n - 1]);
  }
  if (cls === "boat") {
    const at: Record<string, [number, number]> = {
      steering: [60, 97], throttle: kind === "sail" ? [80, 82] : [60, 80], left: [44, 92], right: [76, 92], mainsail: [84, 58], wingsail: [36, 40], mast: [60, 34],
    };
    return at[key] ?? null;
  }
  const y = cls === "balancebot" ? 50 : 74;
  const at: Record<string, [number, number]> = { steering: [60, 24], throttle: [60, 76], left: [30, y], right: [90, y] };
  return at[key] ?? null;
}

function Wheel({ x, y, turn = 0, cls = "rva-idle" }: { x: number; y: number; turn?: number; cls?: string }) {
  return <rect className={cls} x={x - 5} y={y - 11} width="10" height="22" rx="3" transform={turn ? `rotate(${turn} ${x} ${y})` : undefined} />;
}

/** The vehicle from above. `rva-part` is what steers or the left side, `alt` what drives or the right side. */
function Shape({ kind, cls }: { kind: DriveKind; cls: RoverClass }) {
  const omni = OMNI_SEATS[kind];
  if (cls === "boat") {
    const hull = <path className="pas-body" d="M60 4C78 20 82 40 82 58v26H38V58C38 40 42 20 60 4z" />;
    if (omni) {
      return <>{hull}{omni.map((deg, i) => { const [x, y] = seat(deg); return <Wheel key={i} x={x} y={y} turn={omniTurn("omnix", deg)} cls="rva-part alt" />; })}</>;
    }
    return (
      <>
        {hull}
        {kind === "skid" ? (
          <><rect className="rva-part" x="40" y="80" width="9" height="16" rx="3" /><rect className="rva-part alt" x="71" y="80" width="9" height="16" rx="3" /></>
        ) : (
          <><path className="rva-part" d="M57.5 84h5l1.5 14h-8z" />{kind === "sail" ? null : <rect className="rva-part alt" x="54" y="70" width="12" height="14" rx="3" />}</>
        )}
        {kind === "sail" ? <><path className="rva-part alt" d="M60 32Q86 46 82 72Q74 52 60 32z" /><path className="rva-boom" d="M60 32L80 70" /><circle className="rva-idle" cx="60" cy="32" r="3" /></> : null}
      </>
    );
  }
  if (cls === "balancebot") {
    return (
      <>
        <path className="rva-axle" d="M26 50h68" />
        <rect className="pas-body" x="40" y="36" width="40" height="28" rx="6" />
        <Wheel x={30} y={50} cls="rva-part" />
        <Wheel x={90} y={50} cls="rva-part alt" />
      </>
    );
  }
  if (omni) {
    return (
      <>
        <circle className="pas-body" cx="60" cy="50" r="24" />
        {omni.map((deg, i) => { const [x, y] = seat(deg); return <Wheel key={i} x={x} y={y} turn={omniTurn(kind, deg)} cls="rva-part alt" />; })}
      </>
    );
  }
  const skid = kind === "skid";
  return (
    <>
      <path className="rva-axle" d="M30 26h60M30 74h60" />
      <rect className="pas-body" x="42" y="10" width="36" height="80" rx="7" />
      <Wheel x={30} y={26} turn={kind === "steer" ? 20 : 0} cls={skid || kind === "steer" ? "rva-part" : "rva-idle"} />
      <Wheel x={90} y={26} turn={kind === "steer" ? 20 : 0} cls={skid ? "rva-part alt" : kind === "steer" ? "rva-part" : "rva-idle"} />
      <Wheel x={30} y={74} cls={skid ? "rva-part" : kind === "steer" ? "rva-part alt" : "rva-idle"} />
      <Wheel x={90} y={74} cls={skid || kind === "steer" ? "rva-part alt" : "rva-idle"} />
    </>
  );
}

/** The small picture on a choice card. */
export function RoverMark({ kind, cls }: { kind: DriveKind; cls: RoverClass }) {
  return <svg className="pas-mark" viewBox="0 0 120 100" aria-hidden="true"><Shape kind={kind} cls={cls} /></svg>;
}

/** The vehicle large, nose up, each thing an output drives tagged with that output's number. */
export function RoverArt({ kind, cls, rows }: { kind: DriveKind | null; cls: RoverClass; rows: PlanRow[] }) {
  const t = useT();
  if (!kind) return <div className="fs-empty">{t("Nothing on the outputs yet")}</div>;
  return (
    <svg className="pas-art" viewBox="0 -12 120 116" role="img" aria-label={t(driveName(kind, cls))}>
      <path className="pas-nose" d="M60 -10l4 6h-8z" />
      <Shape kind={kind} cls={cls} />
      {rows.map((row) => {
        const at = tagAt(row.key, kind, cls);
        if (!at) return null;
        return (
          <g key={row.key} className={`pas-tag${row.out == null ? " missing" : row.changed ? " changed" : ""}`}>
            <title>{`${t(row.title)} · ${row.out != null ? `SERVO${row.out}` : t("no output")}`}</title>
            <circle cx={at[0]} cy={at[1]} r="6.5" />
            <text x={at[0]} y={at[1] + 2.6}>{row.out ?? "—"}</text>
          </g>
        );
      })}
    </svg>
  );
}
